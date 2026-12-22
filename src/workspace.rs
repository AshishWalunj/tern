//! A workspace window: the projects (a list on the left or a bar on top), the shown project's
//! terminals as tabs, the Files and Git panels and the editor. With the setting on, a section opens
//! as one workspace: its projects share one pane, with every folder in Files, every repository in
//! Git and every terminal as a tab.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;

use gpui_kit::component::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable, TitleBar};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{self, *};
use crate::arrange::{self, Slot};
use crate::bindings::{self, Scope};
use crate::branches::{BranchEvent, BranchPicker};
use crate::editor::{DISK_CHECK, EditorArea, EditorEvent};
use crate::explorer::{Explorer, ExplorerEvent};
use crate::git::{self, DiffBase};
use crate::gitpanel::GitPanelEvent;
use crate::palette::{Mode as PaletteMode, Palette, PaletteEvent, TerminalEntry};
use crate::paths;
use crate::remote::{self, RemoteEvent, RemotePanel};
use crate::repos::Repos;
use crate::settings::{self, NewTerminalIn, ProjectList, Settings};
use crate::settings_page::{SettingsEvent, SettingsPage};
use crate::store::{Group, Panel, ProjectView, Section, TAB_COLORS, TerminalState, WORKSPACE_KEY, Workspace, new_id, project_key, workspace_key};
use crate::terminal::status::Tally;
use crate::terminal::view::{TerminalEvent, TerminalView};
use crate::theme::{self, c};
use crate::ui;
use crate::watch::{self, RepoWatcher};

#[derive(Clone, Copy)]
enum Drag {
    Rail { x0: f32, w0: f32 },
    Panel { x0: f32, w0: f32 },
    Editor { x0: f32, f0: f32, total: f32 },
}

enum Rename {
    Workspace(Entity<InputState>),
    Terminal(String, Entity<InputState>),
    Group(String, Entity<InputState>),
    Section(String, Entity<InputState>),
}

/// Something dragged in the project list or the tab bar.
#[derive(Clone, Debug, PartialEq)]
enum Dragged {
    /// A project (by group id; None: the terminals in no group).
    Project(Option<String>),
    Section(String),
    /// A tab (by terminal id).
    Term(String),
}

/// What a dragged item is over: a project or section in the project list, a tab, or the space
/// after the list.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Project(Option<String>),
    Section(String),
    Term(String),
    End,
}

/// Where a dragged item goes: just before or after what it is over, or into it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Before,
    After,
    Into,
}

type DropAt = Option<(Target, Side)>;

/// What a pane is kept for: a project (by group id; None: the terminals in no group), or a section
/// open as a workspace, whose projects share one pane.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Owner {
    Project(Option<String>),
    Workspace(String),
}

impl Owner {
    /// Its key in `Workspace::projects`, where its open files and side panel are saved.
    fn key(&self) -> String {
        match self {
            Owner::Project(group) => project_key(group),
            Owner::Workspace(sid) => workspace_key(sid),
        }
    }

    fn from_key(key: &str) -> Owner {
        match key.strip_prefix(WORKSPACE_KEY) {
            Some(sid) => Owner::Workspace(sid.to_string()),
            None => Owner::Project(Some(key.to_string()).filter(|k| !k.is_empty())),
        }
    }
}

/// The folders the shown pane shows.
struct PaneRoots {
    /// Each folder with its project (group): a project's one, or each of a workspace's projects'.
    folders: Vec<(PathBuf, Option<String>)>,
    /// The active terminal's folder, which the header's buttons, the branch button and new files use.
    active: PathBuf,
    /// The workspace's name, when one is shown.
    workspace: Option<String>,
}

/// Whose pane a terminal in `group` shows: its section's, when sections open as workspaces and its
/// project is filed under one; else its project's.
fn owner_in(ws: &Workspace, workspaces: bool, group: &Option<String>) -> Owner {
    let section = group.as_ref().and_then(|g| ws.groups.iter().find(|x| &x.id == g)).and_then(|g| g.section.clone());
    match section.filter(|s| workspaces && ws.sections.iter().any(|x| &x.id == s)) {
        Some(sid) => Owner::Workspace(sid),
        None => Owner::Project(group.clone()),
    }
}

/// What a window opens on when that has no terminal: the project (or workspace) on screen when it was
/// saved, or the first of its projects when none of them has one. None: it opens on a terminal.
fn opens_empty(ws: &Workspace, workspaces: bool) -> Option<Owner> {
    let owner = |g: &Group| owner_in(ws, workspaces, &Some(g.id.clone()));
    let saved = ws.shown.as_deref().map(Owner::from_key).filter(|o| ws.groups.iter().any(|g| owner(g) == *o));
    let first = || ws.groups.first().filter(|_| ws.terminals.is_empty()).map(owner);
    saved.or_else(first).filter(|o| !ws.terminals.iter().any(|t| owner_in(ws, workspaces, &t.group) == *o))
}

/// What a project shows beside its terminals: its open files, its file browser and Git panel (with
/// their search, commit message and tab), and which side panel is open. Each project has its own,
/// so switching projects swaps them and nothing of one project shows up in another.
struct Pane {
    editor: Entity<EditorArea>,
    explorer: Entity<Explorer>,
    /// The Git panel: a project's repository, or each of a workspace's.
    git: Entity<Repos>,
    panel: Option<Panel>,
    _subs: Vec<Subscription>,
}

impl Pane {
    fn view(&self, cx: &App) -> ProjectView {
        let ed = self.editor.read(cx);
        ProjectView { open_files: ed.open_files(), active_file: ed.active_file(), preview: ed.preview_file(), panel: self.panel }
    }
}

pub struct WorkspaceView {
    ws: Workspace,
    terminals: Vec<Entity<TerminalView>>,
    active: Option<usize>,
    /// The terminal last shown in each project (by group id; None holds the terminals in no group).
    recent_tab: HashMap<Option<String>, String>,
    /// The terminal last shown in each workspace (by section id).
    recent_ws: HashMap<String, String>,
    /// The pane on screen, and what it belongs to: the active terminal's project, or its workspace.
    pane: Pane,
    shown: Owner,
    /// The other projects' and workspaces' panes, as they were left. Each gets its pane when first
    /// shown.
    away: HashMap<Owner, Pane>,
    /// Whose pane each terminal showed when the panes were last matched to their owners, to tell
    /// where a gone project's (or workspace's) terminals went. A project with no terminal is here
    /// by its group's id.
    last_owner: HashMap<String, Owner>,
    /// The projects (groups) whose terminals were all closed, kept until they are closed themselves.
    idle: HashSet<String>,
    /// Sections open as workspaces (the setting), as this window last followed it.
    workspaces: bool,
    branch: Entity<BranchPicker>,
    focus: FocusHandle,
    git_count: Option<usize>,
    drag: Option<Drag>,
    rename: Option<Rename>,
    /// The project list's rows (or, on top, its items) as last drawn, and where a dragged item
    /// would go there.
    rail_rows: Vec<Target>,
    rail_scroll: ScrollHandle,
    rail_drop: DropAt,
    /// The same for the tab bar's tabs.
    tab_rows: Vec<Target>,
    tab_scroll: ScrollHandle,
    tab_drop: DropAt,
    started: bool,
    window_active: bool,
    handle: AnyWindowHandle,
    /// The Settings page, made when first opened; shown in place of the terminals while open.
    settings_page: Option<Entity<SettingsPage>>,
    settings_open: bool,
    /// Watch the shown pane's repositories (a workspace has several), so the panels follow changes
    /// as they happen.
    watchers: Vec<RepoWatcher>,
    /// The folders last asked to watch (their repositories are looked up only when they change).
    watch_folders: Vec<PathBuf>,
    watch_seq: u64,
    _watch: Option<Task<()>>,
    /// The command palette or quick open, while shown.
    palette: Option<OpenPalette>,
    /// The Remote Access panel, while shown.
    remote: Option<(Entity<RemotePanel>, Subscription)>,
    /// A short message at the bottom of the window, such as what Format document did.
    notice: Option<Notice>,
    notice_seq: u64,
    /// Reading aloud and dictation, while they go on (src/voice.rs).
    reading: Option<Reading>,
    dictating: Option<Dictating>,
    /// What reading aloud last read, as said (for tests).
    last_read: Vec<String>,
    _subs: Vec<Subscription>,
    _disk: Task<()>,
}

/// Height of the title bar.
const TITLE_BAR: f32 = 40.;

/// Width of the collapsed list on the left.
const COLLAPSED_RAIL: f32 = 52.;

/// The title bar's left padding in full screen, where macOS hides the close, minimize and zoom buttons that the
/// title bar otherwise keeps room for: the sidebar button then sits centred over the collapsed list.
const FULL_SCREEN_TITLE_INSET: f32 = 9.;

/// A project in the project list: its row, and what its square shows.
struct RailEntry {
    target: Target,
    name: String,
    color: Option<theme::Token>,
    active: bool,
    /// Its terminals (tabs), and what their programs say they are doing.
    count: usize,
    tally: Tally,
}

/// Reading aloud, while it goes on.
struct Reading {
    pieces: usize,
    at: usize,
    paused: bool,
    speaker: crate::voice::Speaker,
    _task: Task<()>,
}

/// Where dictated words go: where the keyboard was when dictation started.
enum Dictated {
    Terminal(Entity<TerminalView>),
    Editor(Entity<EditorArea>),
    Palette,
}

/// Dictation, while the microphone is on.
struct Dictating {
    into: Dictated,
    /// The words heard so far; they change as more is heard.
    words: String,
    /// Asked to stop: the last words are on their way.
    finishing: bool,
    listening: Option<crate::voice::Listening>,
    _task: Task<()>,
}

struct OpenPalette {
    view: Entity<Palette>,
    /// Where the keyboard was before it opened, to go back to.
    prev_focus: Option<FocusHandle>,
    _sub: Subscription,
}

struct Notice {
    text: String,
    error: bool,
}

impl WorkspaceView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let branch = cx.new(|cx| BranchPicker::new(window, cx));
        // The pane of the project (or workspace) shown first; the others are made when shown.
        let workspaces = cx.global::<Settings>().file.terminal_list.workspaces;
        let first = ws.terminals.iter().find(|t| ws.active_terminal_id.as_ref() == Some(&t.id)).or(ws.terminals.first()).and_then(|t| t.group.clone());
        let empty = opens_empty(&ws, workspaces);
        let shown = empty.clone().unwrap_or_else(|| owner_in(&ws, workspaces, &first));
        let idle = ws.groups.iter().map(|g| g.id.clone()).filter(|g| !ws.terminals.iter().any(|t| t.group.as_ref() == Some(g))).collect();
        let pane = Self::new_pane(ws.projects.get(&shown.key()).cloned().unwrap_or_default(), ws.layout.git_tree, window, cx);
        let mut subs = vec![
            cx.subscribe(&branch, |this, _, e: &BranchEvent, cx| match e {
                BranchEvent::Switched => {
                    // Files, status and every terminal's branch label may have changed.
                    this.refresh_panels(cx);
                    for t in &this.terminals {
                        t.update(cx, |t, cx| t.refresh_branch(cx));
                    }
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                if let WindowBounds::Windowed(b) = window.window_bounds() {
                    this.ws.bounds = Some(crate::store::Bounds {
                        x: f32::from(b.origin.x),
                        y: f32::from(b.origin.y),
                        width: f32::from(b.size.width),
                        height: f32::from(b.size.height),
                    });
                    this.save(cx);
                }
            }),
            cx.observe_window_appearance(window, |_, _, cx| settings::appearance_changed(cx)),
            // Sections opening as workspaces, or not, changes whose pane each terminal shows.
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                let on = cx.global::<Settings>().file.terminal_list.workspaces;
                if on != this.workspaces {
                    this.workspaces = on;
                    this.sync_shown(window, cx);
                    this.save(cx);
                    cx.notify();
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.window_active = window.is_window_active();
                // ⌘ let go in another app (a link opened it, or ⌘Tab) is not heard here.
                this.hover_links(false, window, cx);
                if this.window_active {
                    this.sync_component_accent(cx);
                    this.refresh_panels(cx);
                    this.pane.editor.update(cx, |ed, cx| ed.check_disk(window, cx));
                    settings::check_file(cx);
                    // Tether may have been started or stopped in a terminal; the panel shows more of it.
                    if this.remote.is_some() { crate::tether::look(cx) } else { crate::tether::glance(cx) }
                }
            }),
        ];

        // Ask before closing a window with unsaved files.
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = weak.upgrade() else { return true };
            this.update(cx, |this, cx| this.can_close(window, cx))
        });

        let disk = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(DISK_CHECK).await;
                // A few file-status calls every 2 seconds; cheap enough to run while in the background,
                // where AI agents and builds edit files too. settings.json rides along (one more call).
                let alive = this.update_in(cx, |this, window, cx| {
                    this.pane.editor.update(cx, |ed, cx| ed.check_disk(window, cx));
                    settings::check_file(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let mut view = WorkspaceView {
            terminals: vec![],
            active: None,
            recent_tab: HashMap::new(),
            recent_ws: HashMap::new(),
            pane,
            shown,
            away: HashMap::new(),
            last_owner: HashMap::new(),
            idle,
            workspaces,
            branch,
            focus: cx.focus_handle(),
            git_count: None,
            drag: None,
            rename: None,
            rail_rows: vec![],
            rail_scroll: ScrollHandle::new(),
            rail_drop: None,
            tab_rows: vec![],
            tab_scroll: ScrollHandle::new(),
            tab_drop: None,
            started: false,
            window_active: true,
            handle: window.window_handle(),
            settings_page: None,
            settings_open: false,
            watchers: vec![],
            watch_folders: vec![],
            watch_seq: 0,
            _watch: None,
            palette: None,
            remote: None,
            notice: None,
            notice_seq: 0,
            reading: None,
            dictating: None,
            last_read: vec![],
            _subs: vec![],
            _disk: disk,
            ws,
        };

        // Start each saved terminal in its folder. A window with neither a terminal nor a project
        // starts one; a window whose projects have none starts none.
        let size = view.size_hint(window, cx);
        let saved = if view.ws.terminals.is_empty() && empty.is_none() {
            let folder = if view.ws.folder.as_os_str().is_empty() { paths::home() } else { view.ws.folder.clone() };
            vec![TerminalState::new(folder)]
        } else {
            view.ws.terminals.clone()
        };
        for state in saved {
            let t = view.spawn_terminal(state, size, cx);
            subs.push(t.1);
            view.terminals.push(t.0);
        }
        view._subs = subs;
        let active = view.ws.active_terminal_id.as_ref().and_then(|id| view.terminals.iter().position(|t| &t.read(cx).state.id == id)).unwrap_or(0);
        view.last_owner = view.owners(cx).map(|(id, owner)| (id.clone(), owner)).collect();
        view.show_pane(window, cx);
        match empty {
            Some(_) => view.show_active(window, cx),
            None => view.activate(active, window, cx),
        }
        view.started = true;
        view.save(cx);
        view
    }

    /// Terminal size before the first layout: the window size divided by a typical cell.
    fn size_hint(&self, window: &Window, cx: &App) -> (u16, u16) {
        let vp = window.viewport_size();
        let w = f32::from(vp.width) - self.rail_width(cx) - 40.;
        let h = f32::from(vp.height) - 60.;
        (((w / 8.).max(20.)) as u16, ((h / 17.).max(5.)) as u16)
    }

    fn spawn_terminal(&mut self, state: TerminalState, size: (u16, u16), cx: &mut Context<Self>) -> (Entity<TerminalView>, Subscription) {
        let cli = cx.global::<AppState>().cli_dir.clone();
        let term = cx.new(|cx| TerminalView::new(state, size, cli, cx));
        let sub = cx.subscribe(&term, |this, term, e: &TerminalEvent, cx| this.on_terminal_event(term, e, cx));
        (term, sub)
    }

    fn on_terminal_event(&mut self, term: Entity<TerminalView>, e: &TerminalEvent, cx: &mut Context<Self>) {
        let is_active = self.active.and_then(|i| self.terminals.get(i)) == Some(&term);
        match e {
            TerminalEvent::Info => {
                if is_active {
                    self.later(cx, |this, window, cx| this.sync_panels(window, cx));
                }
                self.save(cx);
                cx.notify();
            }
            TerminalEvent::CommandDone => {
                if is_active {
                    self.refresh_panels(cx);
                }
            }
            TerminalEvent::Status => cx.notify(),
            TerminalEvent::Exited => {
                if let Some(ix) = self.terminals.iter().position(|t| *t == term) {
                    self.remove_terminal(ix, cx);
                }
            }
            TerminalEvent::OpenFile { path, line, column } => {
                self.open_file(path.clone(), line.map(|l| (l, column.unwrap_or(1))), cx);
                // Selected in Files too, but only when it is open: opening it would move the text under the pointer.
                if self.pane.panel == Some(Panel::Files) {
                    let path = path.clone();
                    self.later(cx, move |this, window, cx| {
                        this.pane.explorer.update(cx, |ex, cx| ex.reveal(&path, window, cx));
                    });
                }
            }
            TerminalEvent::OpenFolder(path) => {
                let path = path.clone();
                self.later(cx, move |this, window, cx| {
                    if !this.reveal_in_files(&path, window, cx) {
                        this.show_notice(format!("{} is outside this project, so Files can't show it.", paths::tildify(&path, &paths::home())), true, cx);
                    }
                });
            }
            TerminalEvent::Notice(text) => self.show_notice(text, true, cx),
        }
    }

    /// ⌘ was pressed or let go: the shown terminal marks the link under the pointer, or stops.
    fn hover_links(&mut self, command: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
            t.update(cx, |t, cx| t.hover_links(command, window, cx));
        }
    }

    /// Run `f` with this workspace's window, after the current update finishes.
    fn later(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let handle = self.handle;
        let this = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| f(this, window, cx)));
        });
    }

    fn open_file(&mut self, path: PathBuf, line: Option<(u32, u32)>, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.later(cx, move |this, window, cx| this.pane.editor.update(cx, |ed, cx| ed.open(path, line, true, window, cx)));
    }

    /// Show a file clicked in the file browser in the shown project's preview tab.
    fn preview_file(&mut self, path: PathBuf, line: Option<(u32, u32)>, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.later(cx, move |this, window, cx| this.pane.editor.update(cx, |ed, cx| ed.preview(path, line, window, cx)));
    }

    /// An empty text file with no name yet, in the shown project's editor, to paste into and read.
    fn on_new_text_file(&mut self, _: &NewTextFile, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.pane.editor.update(cx, |ed, cx| ed.new_untitled(window, cx));
    }

    /// What is dropped from Finder on the title bar, the tab bar or the editor, or on Tern's Dock icon
    /// (see app::open_urls): files open in the editor and a folder is shown as a project. Dropped on a
    /// terminal they are typed as paths instead, for the shell or Claude Code (see TerminalView).
    pub fn open_dropped(&mut self, dropped: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for dir in dropped.iter().filter(|p| p.is_dir()) {
            self.show_folder(dir, window, cx);
        }
        // Each opens once a new project is on screen, so it opens beside it.
        for file in dropped.iter().filter(|p| p.is_file()) {
            self.open_file(file.clone(), None, cx);
        }
    }

    // ---------- each project's pane ----------

    /// Every pane with its owner, the shown one first.
    fn panes(&self) -> impl Iterator<Item = (&Owner, &Pane)> {
        std::iter::once((&self.shown, &self.pane)).chain(&self.away)
    }

    /// The editor of an owner that has a pane.
    fn editor_of(&self, owner: &Owner) -> Option<Entity<EditorArea>> {
        let pane = if *owner == self.shown { Some(&self.pane) } else { self.away.get(owner) };
        pane.map(|p| p.editor.clone())
    }

    /// Whose pane a terminal in `group` shows: its project's, or its workspace's.
    fn owner_of(&self, group: &Option<String>) -> Owner {
        owner_in(&self.ws, self.workspaces, group)
    }

    /// Whose pane each terminal shows, by terminal id, and each project with no terminal, by its
    /// group's id.
    fn owners<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = (&'a String, Owner)> {
        let terminals = self.terminals.iter().map(|t| {
            let st = &t.read(cx).state;
            (&st.id, self.owner_of(&st.group))
        });
        let idle = self.ws.groups.iter().filter(|g| self.idle.contains(&g.id)).map(|g| (&g.id, self.owner_of(&Some(g.id.clone()))));
        terminals.chain(idle)
    }

    /// A terminal shows `owner`'s pane, or it is a project kept with none.
    fn exists(&self, owner: &Owner, cx: &App) -> bool {
        self.owners(cx).any(|(_, o)| o == *owner)
    }

    /// Where the terminals (or the project itself, when it has none) went that showed `owner`'s pane
    /// when the panes were last matched: the shown owner if one of them shows it now, else the
    /// first's owner; None if all were closed.
    fn went(&self, owner: &Owner, cx: &App) -> Option<Owner> {
        let mut now = self.owners(cx).filter(|(id, _)| self.last_owner.get(*id) == Some(owner)).map(|(_, o)| o);
        let first = now.next()?;
        Some(if first == self.shown || now.any(|o| o == self.shown) { self.shown.clone() } else { first })
    }

    /// A project's pane, with the files and side panel it had open when it was saved.
    fn new_pane(saved: ProjectView, tree: bool, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let git = cx.new(|cx| Repos::new(tree, window, cx));
        let editor = cx.new(EditorArea::new);
        let _subs = Self::pane_subs(&explorer, &git, &editor, cx);
        editor.update(cx, |ed, cx| ed.restore(&saved.open_files, saved.active_file.as_ref(), saved.preview.as_ref(), window, cx));
        Pane { editor, explorer, git, panel: saved.panel, _subs }
    }

    fn pane_subs(explorer: &Entity<Explorer>, git: &Entity<Repos>, editor: &Entity<EditorArea>, cx: &mut Context<Self>) -> Vec<Subscription> {
        let (ed, ex, repos) = (editor.downgrade(), explorer.downgrade(), git.downgrade());
        vec![
            cx.subscribe(explorer, |this, _, e: &ExplorerEvent, cx| match e {
                ExplorerEvent::PreviewFile(p, line) => this.preview_file(p.clone(), line.map(|l| (l, 1)), cx),
                ExplorerEvent::OpenFile(p, line) => this.open_file(p.clone(), line.map(|l| (l, 1)), cx),
                // A folder in the project the file browser shows: the new terminal is in that project.
                ExplorerEvent::NewTerminal(dir) => this.new_terminal_from_files(dir.clone(), cx),
            }),
            cx.subscribe(git, move |this, git, e: &GitPanelEvent, cx| {
                // Only the shown project's panel is on screen, but another's refresh may still finish.
                let shown = this.pane.git == git;
                match e {
                    GitPanelEvent::OpenDiff { root, file, base } => {
                        let (root, file, base) = (root.clone(), file.clone(), *base);
                        let _ = ed.update(cx, |ed, cx| ed.open_diff(root, file, base, cx));
                    }
                    GitPanelEvent::OpenFile(p) => this.open_file(p.clone(), None, cx),
                    GitPanelEvent::OpenConflict { root, file } => {
                        let (root, file) = (root.clone(), file.clone());
                        let _ = ed.update(cx, |ed, cx| ed.open_conflict(root, file, cx));
                    }
                    GitPanelEvent::Count(n) if shown => {
                        this.git_count = *n;
                        cx.notify();
                    }
                    GitPanelEvent::Head(label) if shown => {
                        let label = label.clone();
                        this.branch.update(cx, |b, cx| b.set_label(label, cx));
                    }
                    GitPanelEvent::Count(_) | GitPanelEvent::Head(_) | GitPanelEvent::ShowAlone => {}
                    GitPanelEvent::Changed => {
                        let _ = ed.update(cx, |ed, cx| ed.refresh_diffs(cx));
                    }
                    GitPanelEvent::OpenCommitDiff { root, commit, file } => {
                        let (root, commit, file) = (root.clone(), commit.clone(), file.clone());
                        let _ = ed.update(cx, |ed, cx| ed.open_commit_diff(root, &commit, file, cx));
                    }
                    GitPanelEvent::TreeView(tree) => {
                        // A list or a tree is one choice for every project.
                        this.ws.layout.git_tree = *tree;
                        for (_, pane) in this.panes() {
                            pane.git.update(cx, |g, cx| g.follow_tree(*tree, cx));
                        }
                        this.save(cx);
                    }
                }
            }),
            cx.subscribe(editor, move |this, editor, e: &EditorEvent, cx| match e {
                EditorEvent::Changed => {
                    this.save(cx);
                    cx.notify();
                    // The keyboard was in the last file, now closed: without it no shortcut would be heard.
                    if this.pane.editor == editor && editor.read(cx).is_empty() {
                        this.later(cx, |this, window, cx| {
                            let editor = this.pane.editor.read(cx);
                            if editor.is_empty() && (window.focused(cx).is_none() || editor.contains_focus(window, cx)) {
                                this.focus_active(window, cx);
                            }
                        });
                    }
                }
                EditorEvent::ActiveFile(p) => {
                    let p = p.clone();
                    let _ = ex.update(cx, |ex, cx| ex.set_active_file(p, cx));
                }
                EditorEvent::Problem(text) => this.show_notice(text.clone(), true, cx),
                EditorEvent::Note(text) => this.show_notice(text.clone(), false, cx),
                // Without waiting for the watcher, which a folder reached through a link may not have.
                EditorEvent::GitChanged(root) => {
                    let _ = repos.update(cx, |g, cx| g.refresh_in(root, true, cx));
                }
                EditorEvent::ShowInFiles(p) => {
                    let p = p.clone();
                    this.later(cx, move |this, window, cx| {
                        this.reveal_in_files(&p, window, cx);
                    });
                }
            }),
        ]
    }

    /// Whose pane the window shows: the project's on screen, or its workspace's. When that is gone (its
    /// section was removed), where it went.
    fn shown_owner(&self, cx: &App) -> Owner {
        match self.shown_project(cx) {
            Some(project) => self.owner_of(&project),
            None => self.went(&self.shown, cx).unwrap_or(Owner::Project(None)),
        }
    }

    /// Show the pane of the project on screen (or its workspace).
    fn sync_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.shown_owner(cx);
        // One with no terminal may have got some: moved into it, or it moved into a workspace with them.
        let tab = match &owner {
            _ if self.active.is_some() => None,
            Owner::Project(p) => self.project_tab(p, cx),
            Owner::Workspace(sid) => self.workspace_tab(sid, cx),
        };
        if let Some(ix) = tab {
            self.activate(ix, window, cx);
            return;
        }
        self.show_owner(owner, window, cx);
    }

    /// Show `owner`'s pane and point it at its folders. Each gets its pane the first time it is
    /// shown. The other panes are matched to their owners as well: terminals may have moved between
    /// projects, sections or closed since.
    fn show_owner(&mut self, owner: Owner, window: &mut Window, cx: &mut Context<Self>) {
        if owner == self.shown {
            self.match_panes(window, cx);
        } else {
            self.pane.git.update(cx, |g, cx| g.set_visible(false, cx));
            let left = std::mem::replace(&mut self.shown, owner.clone());
            // The pane stays on screen when its owner became this one: its terminals were made a
            // group, ungrouped, moved here or their section opened (or closed) as a workspace, and
            // this one had nothing of its own yet. So it does when the window had no terminal left
            // and this is its first again.
            let came_here = self.last_owner.is_empty() || self.went(&left, cx).as_ref() == Some(&owner);
            let renamed = came_here && !self.away.contains_key(&owner) && !self.exists(&left, cx);
            if renamed {
                self.ws.projects.remove(&left.key());
                if let Some(saved) = self.ws.projects.remove(&owner.key()) {
                    self.pane.editor.update(cx, |ed, cx| ed.restore(&saved.open_files, None, None, window, cx));
                }
            } else {
                let pane = match self.away.remove(&owner) {
                    Some(pane) => pane,
                    None => {
                        let saved = self.ws.projects.get(&owner.key()).cloned().unwrap_or_default();
                        Self::new_pane(saved, self.ws.layout.git_tree, window, cx)
                    }
                };
                let hidden = std::mem::replace(&mut self.pane, pane);
                hidden.editor.update(cx, |ed, cx| ed.hide(window, cx));
                self.away.insert(left, hidden);
            }
            self.match_panes(window, cx);
            self.show_pane(window, cx);
        }
        self.sync_panels(window, cx);
    }

    /// The shown pane has just come on screen: its Git panel reads history again if that is its
    /// side panel, and the pane catches up with what changed while another project was shown.
    fn show_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.pane.panel;
        self.pane.git.update(cx, |g, cx| g.set_visible(panel == Some(Panel::Git), cx));
        self.git_count = self.pane.git.read(cx).count(cx);
        self.refresh_panels(cx);
        self.pane.editor.update(cx, |ed, cx| {
            ed.refresh_diffs(cx);
            ed.check_disk(window, cx);
        });
        cx.notify();
    }

    /// Match the panes that are not shown to their owners, after terminals moved between projects
    /// or sections, closed, or sections opened (or closed) as workspaces. An owner that is gone hands
    /// its open files to the one its terminals went to (it was dropped on another, made a group,
    /// ungrouped, or its section opened as a workspace). If they were all closed, its files close
    /// with it, except those with unsaved changes: they move to the shown pane.
    fn match_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Most calls are a switch of terminal, with no terminal moved or closed since the last one.
        let unchanged = self.last_owner.len() == self.terminals.len() + self.idle.len() && self.owners(cx).all(|(id, o)| self.last_owner.get(id) == Some(&o));
        if unchanged {
            return;
        }
        // Owners with a pane, or with files saved for them and not shown since Tern started.
        let saved = self.ws.projects.keys().map(|k| Owner::from_key(k));
        let mut gone: Vec<Owner> = self.away.keys().cloned().chain(saved).filter(|k| *k != self.shown && !self.exists(k, cx)).collect();
        gone.sort();
        gone.dedup();
        let moves: Vec<(Owner, Option<Owner>)> = gone
            .into_iter()
            .map(|owner| {
                let to = self.went(&owner, cx);
                (owner, to)
            })
            .collect();
        for (project, to) in moves {
            let saved = self.ws.projects.remove(&project.key());
            match (self.away.remove(&project), to) {
                (Some(pane), Some(to)) => match self.editor_of(&to) {
                    Some(there) => {
                        let tabs = pane.editor.update(cx, |ed, cx| ed.take_tabs(false, cx));
                        there.update(cx, |ed, cx| ed.adopt(tabs, window, cx));
                    }
                    None => {
                        // It becomes that owner's pane, with the files saved for it too.
                        if let Some(v) = self.ws.projects.remove(&to.key()) {
                            pane.editor.update(cx, |ed, cx| ed.restore(&v.open_files, None, None, window, cx));
                        }
                        self.away.insert(to, pane);
                    }
                },
                (Some(pane), None) => {
                    let tabs = pane.editor.update(cx, |ed, cx| ed.take_tabs(true, cx));
                    self.pane.editor.update(cx, |ed, cx| ed.adopt(tabs, window, cx));
                }
                // Only saved files: they go along, to open when that project is shown.
                (None, Some(to)) => {
                    let Some(v) = saved else { continue };
                    match self.editor_of(&to) {
                        Some(there) => there.update(cx, |ed, cx| ed.restore(&v.open_files, None, None, window, cx)),
                        None => {
                            let there = self.ws.projects.entry(to.key()).or_default();
                            for f in v.open_files {
                                if !there.open_files.contains(&f) {
                                    there.open_files.push(f);
                                }
                            }
                            there.active_file = there.active_file.take().or(v.active_file);
                            there.panel = there.panel.or(v.panel);
                        }
                    }
                }
                (None, None) => {}
            }
        }
        self.last_owner = self.owners(cx).map(|(id, owner)| (id.clone(), owner)).collect();
    }

    // ---------- terminals ----------

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.terminals.len() {
            return;
        }
        if let Some(prev) = self.active.and_then(|i| self.terminals.get(i)).filter(|_| self.active != Some(ix)) {
            prev.update(cx, |t, cx| t.set_visible(false, cx));
        }
        self.active = Some(ix);
        let term = self.terminals[ix].clone();
        let (group, id) = {
            let st = &term.read(cx).state;
            (st.group.clone(), st.id.clone())
        };
        if let Owner::Workspace(sid) = self.owner_of(&group) {
            self.recent_ws.insert(sid, id.clone());
        }
        self.recent_tab.insert(group, id);
        term.update(cx, |t, cx| t.set_visible(true, cx));
        window.focus(&term.focus_handle(cx), cx);
        self.sync_shown(window, cx);
        self.sync_component_accent(cx);
        self.save(cx);
        cx.notify();
    }

    /// Show the active terminal, or with none the project on screen, which has no terminal.
    fn show_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active {
            Some(ix) => self.activate(ix, window, cx),
            None => {
                let owner = self.shown_owner(cx);
                self.show_empty(owner, window, cx);
            }
        }
    }

    /// Show a project (or workspace) that has no terminal.
    fn show_empty(&mut self, owner: Owner, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take().and_then(|i| self.terminals.get(i)) {
            prev.update(cx, |t, cx| t.set_visible(false, cx));
        }
        self.focus_active(window, cx);
        self.show_owner(owner, window, cx);
        self.sync_component_accent(cx);
        self.save(cx);
        cx.notify();
    }

    /// Give the keyboard to the terminal on screen, or with none to the window, for its shortcuts.
    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        let terminal = self.active.and_then(|i| self.terminals.get(i));
        let handle = terminal.map_or_else(|| self.focus.clone(), |t| t.focus_handle(cx));
        window.focus(&handle, cx);
    }

    /// The colour of the project on screen (its group), which this window uses as its accent; None
    /// for the theme's own.
    fn accent(&self, cx: &App) -> Option<theme::Token> {
        let gid = self.shown_project(cx).flatten()?;
        self.ws.groups.iter().find(|g| g.id == gid).and_then(|g| g.color.as_deref()).and_then(theme::tab_color)
    }

    /// The colour a project's rows draw what runs in it with: its own colour, or the theme's accent
    /// when it has none. Not the window's accent, which is the shown project's colour and would
    /// give every project's rows that one project's colour.
    fn project_hue(&self, group: &Option<String>) -> Hsla {
        rgb(self.project_hue_rgb(group)).into()
    }

    fn project_hue_rgb(&self, group: &Option<String>) -> u32 {
        let own = group.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g)).and_then(|g| g.color.as_deref()).and_then(theme::tab_color);
        own.map(theme::hex).unwrap_or_else(theme::own_accent)
    }

    /// The component library's accent (the editor's caret, switches) is one for the whole app: it
    /// follows the window in front.
    fn sync_component_accent(&self, cx: &mut Context<Self>) {
        if self.window_active {
            theme::set_component_accent(self.accent(cx), cx);
        }
    }

    /// The shown pane's folders: a project's one, or each of a workspace's projects' in list order
    /// (for the active terminal's project, the active terminal's folder). A project with no terminal
    /// shows the folder it keeps. None when the window has no project.
    fn pane_roots(&self, cx: &App) -> Option<PaneRoots> {
        let group = self.shown_project(cx)?;
        let root = match self.active.and_then(|i| self.terminals.get(i)) {
            Some(t) => t.read(cx).root(),
            None => self.group_root(&group)?,
        };
        let Owner::Workspace(sid) = self.owner_of(&group) else {
            return Some(PaneRoots { folders: vec![(root.clone(), group)], active: root, workspace: None });
        };
        let mut roots: Vec<(PathBuf, Option<String>)> = vec![];
        for p in self.projects(cx).into_iter().filter(|p| self.section_of(p).as_deref() == Some(sid.as_str())) {
            let folder = match self.project_tab(&p, cx) {
                _ if p == group => root.clone(),
                Some(i) => self.terminals[i].read(cx).root(),
                None => match self.group_root(&p) {
                    Some(folder) => folder,
                    None => continue,
                },
            };
            if !roots.iter().any(|(r, _)| *r == folder) {
                roots.push((folder, p));
            }
        }
        Some(PaneRoots { folders: roots, active: root, workspace: self.section_name(&sid) })
    }

    /// Point the file browser and the Git panel at the active terminal's project, or at every
    /// project of its workspace.
    fn sync_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(PaneRoots { folders, active: root, workspace }) = self.pane_roots(cx) else {
            // No project is left in the window: no branch to show, and nothing to watch.
            self.branch.update(cx, |b, cx| b.set_label(None, cx));
            self.watch_repos(vec![], cx);
            return;
        };
        let folders: Vec<PathBuf> = folders.into_iter().map(|(r, _)| r).collect();
        self.pane.editor.update(cx, |ed, _| ed.set_folders(root.clone(), &folders));
        self.pane.explorer.update(cx, |ex, cx| ex.set_roots(folders.clone(), root.clone(), workspace.clone(), cx));
        self.branch.update(cx, |b, cx| b.set_root(root.clone(), cx));
        self.pane.git.update(cx, |g, cx| g.set_roots(folders.clone(), root, workspace, window, cx));
        // The branch as last read, until the panel reads it again: a pane shown again has it already.
        let head = self.pane.git.read(cx).title_head(cx);
        self.branch.update(cx, |b, cx| b.set_label(head, cx));
        self.watch_repos(folders, cx);
    }

    /// Follow changes in the repositories `folders` are in, whatever makes them.
    fn watch_repos(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.watch_folders == folders {
            return;
        }
        self.watch_folders = folders.clone();
        self.watch_seq += 1;
        let seq = self.watch_seq;
        let task = cx.background_spawn(async move {
            let mut tops: Vec<PathBuf> = vec![];
            for top in folders.iter().filter_map(|f| git::head(f).0) {
                if !tops.contains(&top) {
                    tops.push(top);
                }
            }
            tops
        });
        cx.spawn(async move |this, cx| {
            let tops = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.watch_seq == seq {
                    this.set_watches(tops, cx);
                }
            });
        })
        .detach();
    }

    fn set_watches(&mut self, tops: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.watchers.len() == tops.len() && self.watchers.iter().zip(&tops).all(|(w, t)| w.root == *t) {
            return;
        }
        // One stream per repository, all signalling one task.
        self.watchers.clear();
        self._watch = None;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        self.watchers = tops.iter().filter_map(|top| watch::watch(top, tx.clone())).collect();
        if self.watchers.is_empty() {
            return;
        }
        let handle = self.handle;
        self._watch = Some(cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                // Let a burst of writes settle, then refresh once.
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let alive = cx.update_window(handle, |_, window, cx| this.update(cx, |this, cx| this.on_disk_change(window, cx)));
                if !matches!(alive, Ok(Ok(()))) {
                    break;
                }
                // At most about one refresh a second while files keep changing.
                cx.background_executor().timer(Duration::from_millis(800)).await;
            }
        }));
    }

    /// Files or git's state changed in a watched repository.
    fn on_disk_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changed: Vec<(PathBuf, u8)> = self.watchers.iter().map(|w| (w.root.clone(), w.take())).filter(|(_, bits)| *bits != 0).collect();
        let bits = changed.iter().fold(0, |all, (_, b)| all | b);
        if bits == 0 {
            return;
        }
        let files = bits & watch::FILES != 0;
        self.pane.git.update(cx, |g, cx| {
            for (top, b) in &changed {
                g.refresh_in(top, b & watch::GIT != 0, cx);
            }
        });
        self.pane.editor.update(cx, |ed, cx| {
            ed.refresh_diffs(cx);
            if files {
                ed.check_disk(window, cx);
            }
        });
        if files && self.pane.panel == Some(Panel::Files) {
            self.pane.explorer.update(cx, |ex, cx| ex.refresh_tree(cx));
        }
    }

    /// A command finished or the window came forward: files and git status may have changed.
    fn refresh_panels(&mut self, cx: &mut Context<Self>) {
        self.pane.git.update(cx, |g, cx| g.refresh(cx));
        if self.pane.panel == Some(Panel::Files) {
            self.pane.explorer.update(cx, |ex, cx| ex.refresh(cx));
        }
    }

    /// Open a terminal with `dir` as its own project, after the last terminal in no group.
    fn new_terminal_at(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let at = self.project_end(&None, cx);
        self.add_terminal(dir, None, None, at, cx);
    }

    /// Open a terminal in `dir`, on the folder the project on screen shows and optionally in a group,
    /// and show it. It goes after the group's last terminal, not after the active one, so the tabs
    /// people already have keep their order.
    fn new_terminal_in(&mut self, dir: PathBuf, group: Option<String>, cx: &mut Context<Self>) {
        let at = self.project_end(&group, cx);
        let project = match self.active {
            Some(_) => self.pane_roots(cx).map(|roots| roots.active),
            None => self.shown_project(cx).and_then(|p| self.group_folder(&p)),
        };
        self.add_terminal(dir, project, group, at, cx);
    }

    /// Open a terminal in `dir` at position `at` in the list and show it. Its project, which the
    /// file browser and Git panel show, is `project`, or `dir` when that is None.
    fn add_terminal(&mut self, dir: PathBuf, project: Option<PathBuf>, group: Option<String>, at: usize, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let size = self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).grid_size()).unwrap_or((100, 30));
        if let Some(g) = &group {
            self.idle.remove(g);
        }
        let fresh = TerminalState::new(dir);
        let state = TerminalState { group, project: project.unwrap_or_else(|| fresh.project.clone()), ..fresh };
        let (term, sub) = self.spawn_terminal(state, size, cx);
        self._subs.push(sub);
        self.terminals.insert(at.min(self.terminals.len()), term.clone());
        self.reorder(cx);
        self.later(cx, move |this, window, cx| {
            if let Some(ix) = this.terminals.iter().position(|t| *t == term) {
                this.activate(ix, window, cx);
            }
        });
    }

    /// A terminal from the file browser's "Open a terminal here". In a workspace it joins the
    /// project whose folder `dir` is in, after that project's last terminal.
    fn new_terminal_from_files(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let place = match self.pane_roots(cx) {
            Some(PaneRoots { folders, workspace: Some(_), .. }) => {
                folders.into_iter().filter(|(r, _)| dir.starts_with(r)).max_by_key(|(r, _)| r.components().count())
            }
            _ => None,
        };
        match place {
            Some((root, group)) => {
                let at = self.project_end(&group, cx);
                self.add_terminal(dir, Some(root), group, at, cx);
            }
            // A project with no terminal gets its first this way.
            None => {
                let group = self.shown_project(cx).flatten().filter(|_| self.active.is_none());
                self.new_terminal_in(dir, group, cx);
            }
        }
    }

    /// The project on screen (None inside: the terminals in no group): the active terminal's, or the
    /// one shown with no terminal, which in a workspace is its first. None when the window has none.
    fn shown_project(&self, cx: &App) -> Option<Option<String>> {
        if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
            return Some(t.read(cx).state.group.clone());
        }
        match &self.shown {
            Owner::Project(Some(g)) => self.ws.groups.iter().any(|x| &x.id == g).then(|| Some(g.clone())),
            Owner::Project(None) => (!self.project_members(&None, cx).is_empty()).then_some(None),
            Owner::Workspace(sid) => self.projects(cx).into_iter().find(|p| self.section_of(p).as_ref() == Some(sid)),
        }
    }

    fn group(&self, project: &Option<String>) -> Option<&Group> {
        project.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g))
    }

    /// The folder a project keeps, where its first terminal opens when it has none.
    fn group_folder(&self, project: &Option<String>) -> Option<PathBuf> {
        self.group(project).map(|g| g.folder.clone()).filter(|f| f.is_absolute())
    }

    /// What its panels show while it has none: the repository that folder is in, or the folder.
    fn group_root(&self, project: &Option<String>) -> Option<PathBuf> {
        self.group(project).and_then(|g| g.root.clone()).or_else(|| self.group_folder(project))
    }

    /// The project with no terminal that was added on `dir`.
    fn empty_project_at(&self, dir: &std::path::Path) -> Option<String> {
        self.ws.groups.iter().find(|g| self.idle.contains(&g.id) && g.folder == dir).map(|g| g.id.clone())
    }

    /// Where a new terminal starts: the active terminal's folder, or with none the folder of the
    /// project on screen.
    fn current_dir(&self, cx: &App) -> PathBuf {
        let active = self.active.and_then(|i| self.terminals.get(i)).map(|t| t.read(cx).info.cwd.clone());
        active
            .or_else(|| self.group_folder(&self.shown_project(cx)?))
            .unwrap_or_else(|| if self.ws.folder.as_os_str().is_empty() { paths::home() } else { self.ws.folder.clone() })
    }

    fn close_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.terminals.get(ix) else { return };
        if let Some(program) = term.read(cx).info.process.clone() {
            let answer = window.prompt(
                PromptLevel::Warning,
                "Close this terminal?",
                Some(&format!("{program} is still running in it and will be stopped.")),
                &["Close terminal", "Cancel"],
                cx,
            );
            let term = term.clone();
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(ix) = this.terminals.iter().position(|t| *t == term) {
                            this.remove_terminal(ix, cx);
                        }
                    });
                }
            })
            .detach();
            return;
        }
        self.remove_terminal(ix, cx);
    }

    fn remove_terminal(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.terminals.len() {
            return;
        }
        let mut group = self.terminals[ix].read(cx).state.group.clone();
        // The project stays when its last terminal closes.
        if self.project_members(&group, cx).len() == 1 {
            group = self.keep_project(ix, cx);
        }
        let owner = self.owner_of(&group);
        // Dropping the view ends its shell.
        self.terminals.remove(ix);
        self.prune_groups(cx);
        // The next terminal in the same project takes its place, else the one before it in the
        // project, else one of its workspace's. Another project's never does: this one stays shown.
        let n = self.terminals.len();
        let nearest = |shows: &dyn Fn(&Option<String>) -> bool| {
            let shows = |i: &usize| shows(&self.terminals[*i].read(cx).state.group);
            (ix..n).find(shows).or_else(|| (0..ix.min(n)).rev().find(shows))
        };
        let was_active = self.active == Some(ix);
        self.active = match self.active {
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => nearest(&|g| *g == group).or_else(|| nearest(&|g| self.owner_of(g) == owner)),
            other => other,
        };
        // Both read what is active by then: closing a project's terminals runs this once for each.
        if was_active {
            self.later(cx, |this, window, cx| this.show_active(window, cx));
        } else {
            self.later(cx, |this, window, cx| this.sync_shown(window, cx));
        }
        self.save(cx);
        cx.notify();
    }

    /// Keep the project of a terminal that is closing, its last: it stays in the list where it is, on
    /// the folder it was added on and what its panels show. Returns its group, which the terminals in
    /// no group become.
    fn keep_project(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<String> {
        let (opened, repository) = {
            let t = self.terminals[ix].read(cx);
            (t.state.project.clone(), t.repository())
        };
        let gid = self.terminals[ix].read(cx).state.group.clone().or_else(|| self.keep_loose(cx))?;
        if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
            // Not a folder it has left: its last terminal may have been moved here from another project.
            if !g.folder.starts_with(repository.as_ref().unwrap_or(&opened)) {
                g.folder = opened;
                g.root = None;
            }
            // One closed before its repository was looked up leaves the one noted before.
            if repository.is_some() {
                g.root = repository.filter(|r| *r != g.folder);
            }
        }
        // With no terminal its place in the list comes from the order of the groups.
        let order = self.projects(cx);
        self.sort_groups(&order);
        self.idle.insert(gid.clone());
        Some(gid)
    }

    /// Make the terminals in no group a group, named as they were and with no colour, so that they
    /// stay a project with none of them left. What was theirs is the group's: nothing moves.
    fn keep_loose(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let folder = self.terminals[self.project_tab(&None, cx)?].read(cx).state.project.clone();
        let group = Group { id: new_id(), name: self.project_name(&None, cx), color: None, section: None, folder, root: None };
        let gid = group.id.clone();
        for i in self.project_members(&None, cx) {
            self.terminals[i].update(cx, |t, _| t.state.group = Some(gid.clone()));
        }
        self.ws.groups.push(group);
        self.place_group(&Some(gid.clone()), &None, cx);
        let (from, to) = (Owner::Project(None), Owner::Project(Some(gid.clone())));
        if self.shown == from {
            self.shown = to.clone();
        }
        if let Some(pane) = self.away.remove(&from) {
            self.away.insert(to.clone(), pane);
        }
        if let Some(view) = self.ws.projects.remove(&from.key()) {
            self.ws.projects.insert(to.key(), view);
        }
        if let Some(id) = self.recent_tab.remove(&None) {
            self.recent_tab.insert(Some(gid.clone()), id);
        }
        for owner in self.last_owner.values_mut().filter(|o| **o == from) {
            *owner = to.clone();
        }
        Some(gid)
    }

    // ---------- tab colours and groups ----------

    fn term_ix(&self, id: &str, cx: &App) -> Option<usize> {
        self.terminals.iter().position(|t| t.read(cx).state.id == id)
    }

    fn set_tab_color(&mut self, id: &str, color: Option<String>, cx: &mut Context<Self>) {
        if let Some(ix) = self.term_ix(id, cx) {
            self.terminals[ix].update(cx, |t, _| t.state.color = color);
            self.save(cx);
            cx.notify();
        }
    }

    fn copy_path(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.term_ix(id, cx) {
            let path = self.terminals[ix].read(cx).info.cwd.display().to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(path));
        }
    }

    /// Puts a project's folder on the clipboard: the repository (or folder) the terminal it shows
    /// was opened in, which its name comes from.
    fn copy_project_path(&mut self, project: &Option<String>, cx: &mut Context<Self>) {
        let path = self.project_tab(project, cx).map(|ix| self.terminals[ix].read(cx).root()).or_else(|| self.group_root(project));
        if let Some(path) = path {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        }
    }

    fn reveal_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.term_ix(id, cx) {
            let path = self.terminals[ix].read(cx).info.cwd.clone();
            cx.reveal_path(&path);
        }
    }

    fn rename_terminal_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        // After the menu has closed, so it does not take focus back from the text field.
        self.later(cx, move |this, window, cx| {
            if let Some(ix) = this.term_ix(&id, cx) {
                this.start_rename_terminal(ix, window, cx);
            }
        });
    }

    fn close_terminal_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        self.later(cx, move |this, window, cx| {
            if let Some(ix) = this.term_ix(&id, cx) {
                this.close_terminal(ix, window, cx);
            }
        });
    }

    /// A new group for a project whose folder is `folder`.
    fn create_group(&mut self, name: String, folder: PathBuf) -> String {
        let used: Vec<Option<String>> = self.ws.groups.iter().map(|g| g.color.clone()).collect();
        let group = Group { id: new_id(), name, color: Some(theme::next_group_color(&used)), section: None, folder, root: None };
        let id = group.id.clone();
        self.ws.groups.push(group);
        id
    }

    /// Put every terminal in this terminal's project (same git repository, or same folder outside
    /// one) into one group: the group one of them is already in, or a new one named after the project.
    fn group_project(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.term_ix(id, cx) else { return };
        let root = self.terminals[ix].read(cx).root();
        let members: Vec<usize> = (0..self.terminals.len()).filter(|&i| self.terminals[i].read(cx).root() == root).collect();
        let existing = self.terminals[ix].read(cx).state.group.clone().or_else(|| members.iter().find_map(|&i| self.terminals[i].read(cx).state.group.clone()));
        let new = existing.is_none();
        let gid = existing.unwrap_or_else(|| self.create_group(paths::file_name(&root), root.clone()));
        for i in members {
            let gid = gid.clone();
            self.terminals[i].update(cx, |t, _| t.state.group = Some(gid));
        }
        if new {
            self.place_group(&Some(gid), &None, cx);
        }
        self.after_group_change(cx);
    }

    fn move_to_group(&mut self, id: &str, gid: Option<String>, cx: &mut Context<Self>) {
        if let Some(ix) = self.term_ix(id, cx) {
            // A project with no terminal keeps its place in the list, which is the terminal's to take.
            let empty = gid.as_ref().is_some_and(|g| self.idle.contains(g));
            let to = empty.then(|| self.joins_at(&gid, cx));
            let new = !empty && self.project_members(&gid, cx).is_empty();
            let left = self.terminals[ix].read(cx).state.group.clone();
            self.terminals[ix].update(cx, |t, _| t.state.group = gid.clone());
            if let Some(to) = to {
                self.apply_order(arrange::move_to(self.terminals.len(), &[ix], to));
            } else if new {
                self.place_group(&gid, &left, cx);
            }
            self.after_group_change(cx);
        }
    }

    /// Start a group with this terminal, and let you name it.
    fn move_to_new_group(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.term_ix(id, cx) else { return };
        let root = self.terminals[ix].read(cx).root();
        let gid = self.create_group(paths::file_name(&root), root);
        self.move_to_group(id, Some(gid.clone()), cx);
        self.later(cx, move |this, window, cx| this.start_rename_group(&gid, window, cx));
    }

    fn after_group_change(&mut self, cx: &mut Context<Self>) {
        self.reorder(cx);
        self.prune_groups(cx);
        self.sync_component_accent(cx);
        // The active terminal may be in another project now, and a project's files go where its
        // terminals went.
        self.later(cx, |this, window, cx| this.sync_shown(window, cx));
        self.save(cx);
        cx.notify();
    }

    /// Keep each section's projects together, and each project's terminals, where each first
    /// appears (see `arrange::tidy`), with the projects that have no terminal between them.
    fn reorder(&mut self, cx: &App) {
        self.apply_order(arrange::tidy(&self.slots(cx)));
        let order = self.projects(cx);
        self.set_project_order(&order, cx);
    }

    /// Where each terminal sits in the list.
    fn slots(&self, cx: &App) -> Vec<Slot> {
        let slot = |t: &Entity<TerminalView>| {
            let group = t.read(cx).state.group.clone();
            Slot { section: self.section_of(&group), group }
        };
        self.terminals.iter().map(slot).collect()
    }

    /// Put the projects in `order`: their terminals, and their groups, which hold the places of
    /// those with no terminal.
    fn set_project_order(&mut self, order: &[Option<String>], cx: &App) {
        self.sort_groups(order);
        self.apply_order(arrange::follow(&self.slots(cx), order));
    }

    /// Give a group just made, or the first terminals in no group, its place among the groups: that of
    /// the project its terminals left, or beside it while that has some, on the side they are on in
    /// the list. Left at the end, it would pass the projects with no terminal that are there.
    fn place_group(&mut self, new: &Option<String>, left: &Option<String>, cx: &App) {
        let mut order: Vec<Option<String>> = self.ws.groups.iter().map(|g| Some(g.id.clone())).collect();
        order.insert(self.ws.loose_at.min(order.len()), None);
        order.retain(|p| p != new);
        let first = |p: &Option<String>| self.project_members(p, cx).first().copied();
        let Some(at) = order.iter().position(|p| p == left) else { return };
        let after = first(left).is_some_and(|l| first(new).is_some_and(|n| n > l));
        order.insert(at + after as usize, new.clone());
        self.sort_groups(&order);
    }

    fn sort_groups(&mut self, order: &[Option<String>]) {
        self.ws.loose_at = order.iter().position(Option::is_none).unwrap_or(order.len());
        self.ws.groups.sort_by_key(|g| order.iter().position(|p| p.as_ref() == Some(&g.id)).unwrap_or(order.len()));
    }

    /// Put the terminals in `order` (their current positions); the active one stays active.
    fn apply_order(&mut self, order: Vec<usize>) {
        let active = self.active.and_then(|i| self.terminals.get(i).cloned());
        self.terminals = order.into_iter().map(|i| self.terminals[i].clone()).collect();
        self.active = active.and_then(|a| self.terminals.iter().position(|t| *t == a));
    }

    /// Drop groups with no terminals left, unless they were closed in them rather than moved away,
    /// then sections with no groups left.
    fn prune_groups(&mut self, cx: &App) {
        let used: HashSet<String> = self.terminals.iter().filter_map(|t| t.read(cx).state.group.clone()).collect();
        self.idle.retain(|g| !used.contains(g));
        let stays = |g: &Group| used.contains(&g.id) || self.idle.contains(&g.id);
        self.ws.loose_at = self.ws.groups.iter().take(self.ws.loose_at).filter(|g| stays(g)).count();
        self.ws.groups.retain(stays);
        let filed: HashSet<String> = self.ws.groups.iter().filter_map(|g| g.section.clone()).collect();
        self.ws.sections.retain(|s| filed.contains(&s.id));
    }

    fn group_members(&self, gid: &str, cx: &App) -> Vec<Entity<TerminalView>> {
        self.terminals.iter().filter(|t| t.read(cx).state.group.as_deref() == Some(gid)).cloned().collect()
    }

    fn set_group_color(&mut self, gid: &str, color: Option<String>, cx: &mut Context<Self>) {
        if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
            g.color = color;
        }
        self.sync_component_accent(cx);
        self.save(cx);
        cx.notify();
    }

    fn new_terminal_in_group(&mut self, gid: &str, cx: &mut Context<Self>) {
        self.new_terminal_in_project(Some(gid.to_string()), cx);
    }

    /// A terminal after the project's last one, in the folder of the terminal the project shows and
    /// in that terminal's project; a project with none keeps its folder for its first.
    fn new_terminal_in_project(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        let shown = self.project_tab(&project, cx).map(|i| self.terminals[i].read(cx));
        let kept = self.group_folder(&project);
        let dir = shown.map(|t| t.info.cwd.clone()).or_else(|| kept.clone()).unwrap_or_else(|| self.current_dir(cx));
        let folder = shown.map(|t| t.root()).or(kept);
        let at = self.project_end(&project, cx);
        self.add_terminal(dir, folder, project, at, cx);
    }

    /// Close every terminal in a project (a group, or the terminals in no group), after asking. The
    /// project stays in the list; `remove` takes it out too, and one with no terminal goes unasked.
    fn close_project(&mut self, project: Option<String>, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let members: Vec<Entity<TerminalView>> = self.project_members(&project, cx).into_iter().map(|i| self.terminals[i].clone()).collect();
        if members.is_empty() {
            if let Some(gid) = project.filter(|_| remove) {
                self.remove_project(&gid, window, cx);
            }
            return;
        }
        let name = self.project_name(&project, cx);
        let running: Vec<String> = members.iter().filter_map(|t| t.read(cx).info.process.clone()).collect();
        let detail = if running.is_empty() {
            "Their shells will be ended.".to_string()
        } else {
            format!("{} still running and will be stopped.", running.join(", ") + if running.len() == 1 { " is" } else { " are" })
        };
        let message = match (remove, members.len()) {
            (false, 1) => format!("Close the terminal in {name}?"),
            (false, n) => format!("Close the {n} terminals in {name}?"),
            (true, 1) => format!("Close {name} and its terminal?"),
            (true, n) => format!("Close {name} and its {n} terminals?"),
        };
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &["Close", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    // The terminals in no group become one, which is what is removed.
                    let gid = if remove { project.or_else(|| this.keep_loose(cx)) } else { None };
                    for t in members {
                        if let Some(ix) = this.terminals.iter().position(|x| *x == t) {
                            this.remove_terminal(ix, cx);
                        }
                    }
                    if let Some(gid) = gid {
                        this.remove_project(&gid, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Take a project out of the list, once it has no terminal. Its files close with it, except those
    /// with unsaved changes (see `match_panes`). If it was on screen the next project takes its place,
    /// or the one before it.
    fn remove_project(&mut self, gid: &str, window: &mut Window, cx: &mut Context<Self>) {
        // One opened in it while the question was up keeps it.
        if !self.idle.contains(gid) {
            return;
        }
        let project = Some(gid.to_string());
        let order = self.projects(cx);
        let was_shown = self.shown_project(cx).as_ref() == Some(&project);
        let at = order.iter().position(|p| *p == project).unwrap_or(0);
        let next = order.get(at + 1).or_else(|| order.get(at.checked_sub(1)?)).cloned();
        self.idle.remove(gid);
        self.recent_tab.remove(&project);
        self.prune_groups(cx);
        match next {
            _ if !was_shown => self.sync_shown(window, cx),
            Some(next) => self.select_project(next, window, cx),
            None => self.show_empty(Owner::Project(None), window, cx),
        }
        self.save(cx);
        cx.notify();
    }

    fn start_rename_group(&mut self, gid: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.ws.groups.iter().find(|g| g.id == gid).map(|g| g.name.clone()) else { return };
        let input = self.rename_input(name, window, cx);
        self.rename = Some(Rename::Group(gid.to_string(), input));
        cx.notify();
    }

    // ---------- projects ----------

    /// The projects are in a bar along the top rather than the list on the left.
    fn projects_on_top(&self, cx: &App) -> bool {
        cx.global::<Settings>().file.terminal_list.projects == ProjectList::Top
    }

    /// How wide the project list on the left is drawn: none when the projects are on top.
    fn rail_width(&self, cx: &App) -> f32 {
        match (self.projects_on_top(cx), self.ws.layout.rail_collapsed) {
            (true, _) => 0.,
            (false, true) => COLLAPSED_RAIL,
            (false, false) => self.ws.layout.rail_width,
        }
    }

    /// Projects in list order: each group, and None for the terminals in no group.
    fn projects(&self, cx: &App) -> Vec<Option<String>> {
        let mut kept: Vec<Slot> = self.ws.groups.iter().map(|g| Slot { section: g.section.clone(), group: Some(g.id.clone()) }).collect();
        kept.insert(self.ws.loose_at.min(kept.len()), Slot { section: None, group: None });
        arrange::projects(&self.slots(cx), &kept)
    }

    /// Positions of a project's terminals in the list.
    fn project_members(&self, project: &Option<String>, cx: &App) -> Vec<usize> {
        (0..self.terminals.len()).filter(|&i| &self.terminals[i].read(cx).state.group == project).collect()
    }

    /// What the programs in these terminals say they are doing, counted as it is drawn: the
    /// terminals are the only record of it.
    fn tally(&self, members: &[usize], cx: &App) -> Tally {
        Tally::of(members.iter().filter_map(|&i| self.terminals.get(i)).map(|t| t.read(cx).status))
    }

    /// The dots of a section whose projects are folded away, which have no rows to show them.
    fn folded_dots(&self, section: &Section, cx: &App) -> Option<Div> {
        let tally = self.tally(&self.section_members(&section.id, cx), cx);
        ui::status_dots(tally).filter(|_| section.collapsed)
    }

    /// Where a new terminal in a project goes: after the project's last one. A project with none
    /// keeps its place in the list: before the next project's first.
    fn project_end(&self, project: &Option<String>, cx: &App) -> usize {
        let members = self.project_members(project, cx);
        if members.is_empty() {
            let next = self.projects(cx).into_iter().skip_while(|p| p != project).find_map(|p| self.project_members(&p, cx).first().copied());
            return next.unwrap_or(self.terminals.len());
        }
        arrange::after_last(&members, self.terminals.len())
    }

    /// Where a terminal moved into a project goes, for `arrange::move_to`: after its last one. A
    /// project with none keeps its place in the list. Read before the terminal changes project.
    fn joins_at(&self, project: &Option<String>, cx: &App) -> Option<(usize, bool)> {
        match self.project_members(project, cx).last() {
            Some(&last) => Some((last, true)),
            None => Some((self.project_end(project, cx), false)).filter(|(i, _)| *i < self.terminals.len()),
        }
    }

    /// The terminal a project shows: the one last shown in it, else its first.
    fn project_tab(&self, project: &Option<String>, cx: &App) -> Option<usize> {
        let members = self.project_members(project, cx);
        let recent = self.recent_tab.get(project).and_then(|id| self.term_ix(id, cx)).filter(|ix| members.contains(ix));
        recent.or(members.first().copied())
    }

    /// A group's name; terminals in no group are named after the folder of the one they show.
    fn project_name(&self, project: &Option<String>, cx: &App) -> String {
        match project.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g)) {
            Some(g) => g.name.clone(),
            None => self.project_tab(project, cx).map(|i| paths::file_name(&self.terminals[i].read(cx).root())).unwrap_or_default(),
        }
    }

    /// Make the terminals in no group a group of their own, named as their project was, so the
    /// project can be renamed or coloured. Returns the group's id.
    fn adopt_loose(&mut self, cx: &mut Context<Self>) -> String {
        let name = self.project_name(&None, cx);
        let folder = self.project_tab(&None, cx).map(|i| self.terminals[i].read(cx).root()).unwrap_or_default();
        let gid = self.create_group(name, folder);
        for i in self.project_members(&None, cx) {
            let g = gid.clone();
            self.terminals[i].update(cx, |t, _| t.state.group = Some(g));
        }
        self.place_group(&Some(gid.clone()), &None, cx);
        // The project keeps showing the same tab.
        if let Some(id) = self.recent_tab.remove(&None) {
            self.recent_tab.insert(Some(gid.clone()), id);
        }
        self.after_group_change(cx);
        gid
    }

    fn rename_project(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        let gid = project.unwrap_or_else(|| self.adopt_loose(cx));
        // After the menu has closed, so it does not take focus back from the text field.
        self.later(cx, move |this, window, cx| this.start_rename_group(&gid, window, cx));
    }

    fn color_project(&mut self, project: Option<String>, color: Option<String>, cx: &mut Context<Self>) {
        let gid = project.unwrap_or_else(|| self.adopt_loose(cx));
        self.set_group_color(&gid, color, cx);
    }

    fn select_project(&mut self, project: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.project_tab(&project, cx) {
            self.activate(ix, window, cx);
            return;
        }
        match self.owner_of(&project) {
            // With no terminal of its own, it shows its workspace.
            Owner::Workspace(sid) => self.select_workspace(&sid, window, cx),
            owner if self.exists(&owner, cx) => self.show_empty(owner, window, cx),
            _ => {}
        }
    }

    /// Show what a row of the project list stands for: a project, or a section's workspace.
    fn select_target(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        match target {
            Target::Project(project) => self.select_project(project.clone(), window, cx),
            Target::Section(sid) => self.select_workspace(sid, window, cx),
            Target::Term(_) | Target::End => {}
        }
    }

    // ---------- workspaces: sections whose projects share one pane ----------

    fn section_name(&self, sid: &str) -> Option<String> {
        self.ws.sections.iter().find(|s| s.id == sid).map(|s| s.name.clone())
    }

    /// Positions of the terminals an owner shows as tabs: a project's, or every terminal of a
    /// workspace's projects.
    fn owner_members(&self, owner: &Owner, cx: &App) -> Vec<usize> {
        match owner {
            Owner::Project(group) => self.project_members(group, cx),
            Owner::Workspace(sid) => self.section_members(sid, cx),
        }
    }

    /// The tabs on screen, which ⌥⌘1…⌥⌘9 and ⇧⌘[ / ⇧⌘] move through: the shown project's, or its
    /// workspace's.
    fn shown_members(&self, cx: &App) -> Vec<usize> {
        self.shown_project(cx).map(|p| self.owner_members(&self.owner_of(&p), cx)).unwrap_or_default()
    }

    /// The terminal a workspace shows: the one last shown in it, else its first.
    fn workspace_tab(&self, sid: &str, cx: &App) -> Option<usize> {
        let members = self.section_members(sid, cx);
        let recent = self.recent_ws.get(sid).and_then(|id| self.term_ix(id, cx)).filter(|ix| members.contains(ix));
        recent.or(members.first().copied())
    }

    fn select_workspace(&mut self, sid: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let owner = Owner::Workspace(sid.to_string());
        if let Some(ix) = self.workspace_tab(sid, cx) {
            self.activate(ix, window, cx);
        } else if self.exists(&owner, cx) {
            self.show_empty(owner, window, cx);
        }
    }

    /// The section shown as a workspace, if one is.
    fn shown_workspace(&self, cx: &App) -> Option<String> {
        match self.shown_project(cx).map(|p| self.owner_of(&p)) {
            Some(Owner::Workspace(sid)) => Some(sid),
            _ => None,
        }
    }

    /// A folder as a new project, with one terminal in it, at the end of the list. One kept with no
    /// terminal gets its terminal back instead.
    fn add_project(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Some(gid) = self.empty_project_at(&dir) {
            self.new_terminal_in_project(Some(gid), cx);
            return;
        }
        let gid = self.create_group(paths::file_name(&dir), dir.clone());
        self.add_terminal(dir, None, Some(gid), self.terminals.len(), cx);
    }

    /// Shows the project `dir` is open as, or adds it as one. The tab a project shows comes first, so
    /// that a project already on screen stays on its tab.
    fn show_folder(&mut self, dir: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.projects(cx).into_iter().filter_map(|p| self.project_tab(&p, cx)).chain(0..self.terminals.len());
        // In a repository's subfolder a terminal's root is the repository, and `project` is the folder.
        let open = tabs.into_iter().find(|&ix| {
            self.terminals.get(ix).is_some_and(|t| {
                let t = t.read(cx);
                t.state.project == dir || t.root() == dir
            })
        });
        match open {
            Some(ix) => {
                self.leave_settings(cx);
                self.activate(ix, window, cx);
            }
            None => match self.empty_project_at(dir) {
                Some(gid) => self.select_target(&Target::Project(Some(gid)), window, cx),
                None => self.add_project(dir.to_path_buf(), cx),
            },
        }
    }

    fn select_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        if let Some(&ix) = self.shown_members(cx).get(n) {
            self.activate(ix, window, cx);
        }
    }

    /// The projects in order, a workspace as one: what ⌘1…⌘9 pick and the collapsed list shows.
    fn rail_entries(&self, cx: &App) -> Vec<RailEntry> {
        let mut seen = HashSet::new();
        let shown = self.shown_project(cx).map(|p| self.owner_of(&p));
        self.projects(cx)
            .into_iter()
            .filter_map(|group| {
                let owner = self.owner_of(&group);
                let active = shown.as_ref() == Some(&owner);
                if let Owner::Workspace(sid) = owner {
                    if !seen.insert(sid.clone()) {
                        return None;
                    }
                    let members = self.section_members(&sid, cx);
                    return Some(RailEntry {
                        name: self.section_name(&sid).unwrap_or_default(),
                        color: None,
                        active,
                        count: members.len(),
                        tally: self.tally(&members, cx),
                        target: Target::Section(sid),
                    });
                }
                let members = self.project_members(&group, cx);
                let found = group.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g));
                Some(RailEntry {
                    name: self.project_name(&group, cx),
                    color: found.and_then(|g| g.color.as_deref()).and_then(theme::tab_color),
                    active,
                    count: members.len(),
                    tally: self.tally(&members, cx),
                    target: Target::Project(group),
                })
            })
            .collect()
    }

    /// Collapse the list on the left to its squares, or expand it again. Saved with the workspace.
    /// With the projects on top there is no list on the left to collapse.
    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.projects_on_top(cx) {
            return;
        }
        let collapsed = !self.ws.layout.rail_collapsed;
        self.ws.layout.rail_collapsed = collapsed;
        if collapsed {
            // A name being edited in the list goes with it, and the keyboard goes to the terminal.
            if !matches!(self.rename, Some(Rename::Workspace(..)) | None) {
                self.rename = None;
            }
            self.rail_drop = None;
            self.focus_active(window, cx);
        }
        self.save(cx);
        cx.notify();
    }

    /// ⌘1…⌘9: the nth project in the list, at the tab it showed last.
    fn select_project_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        if let Some(entry) = self.rail_entries(cx).get(n) {
            self.select_target(&entry.target, window, cx);
        }
    }

    /// The project after the shown one in the list, or before it, round from one end to the other.
    fn cycle_project(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.rail_entries(cx);
        let at = entries.iter().position(|e| e.active).unwrap_or(0) as isize;
        if !entries.is_empty() {
            self.select_project_nth((at + step).rem_euclid(entries.len() as isize) as usize, window, cx);
        }
    }

    // ---------- the command palette and quick open ----------

    fn open_palette(&mut self, mode: PaletteMode, window: &mut Window, cx: &mut Context<Self>) {
        // ⇧⌘P again (or ⌘P in quick open) closes it, as in other editors.
        if self.palette.as_ref().is_some_and(|p| p.view.read(cx).mode() == mode) {
            self.close_palette(window, cx);
            return;
        }
        let prev_focus = match self.palette.take() {
            Some(open) => open.prev_focus,
            None => window.focused(cx),
        };
        let root = match self.active.and_then(|i| self.terminals.get(i)) {
            Some(t) => t.read(cx).root(),
            None => self.current_dir(cx),
        };
        let home = paths::home();
        let terminals = self
            .terminals
            .iter()
            .map(|t| {
                let t = t.read(cx);
                TerminalEntry { id: t.state.id.clone(), name: t.display_name(), folder: paths::abbreviate(&t.info.cwd, &home, 3) }
            })
            .collect();
        let rendered = self.pane.editor.read(cx).is_rendered().filter(|_| !self.settings_open);
        let view = cx.new(|cx| Palette::new(mode, root, terminals, rendered, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, palette, e: &PaletteEvent, window, cx| {
            // A palette replaced by another (the palette's "Go to file…") may still report closing.
            if this.palette.as_ref().is_none_or(|p| &p.view != palette) {
                return;
            }
            match e {
                PaletteEvent::Close => this.close_palette(window, cx),
                PaletteEvent::OpenFile(path) => this.open_file(path.clone(), None, cx),
                PaletteEvent::Terminal(id) => {
                    if let Some(ix) = this.term_ix(id, cx) {
                        this.leave_settings(cx);
                        this.activate(ix, window, cx);
                    }
                }
            }
        });
        view.update(cx, |p, cx| p.focus_query(window, cx));
        self.palette = Some(OpenPalette { view, prev_focus, _sub: sub });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.palette.take() else { return };
        // Back to where the keyboard was, unless what was picked moved it (to a terminal, say).
        if open.view.read(cx).has_focus(window, cx)
            && let Some(prev) = open.prev_focus
        {
            window.focus(&prev, cx);
        }
        cx.notify();
    }

    // ---------- formatting ----------

    /// Runs the formatter for the open file's type on its text, which stays unsaved until ⌘S.
    fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.pane.editor.clone();
        let (file, text) = {
            let ed = editor.read(cx);
            (ed.active_file(), ed.active_text(cx))
        };
        let (Some(file), Some(text)) = (file, text) else {
            self.show_notice("Open a file to format it. Tern picks the formatter from the file's type, so save a new file first.", true, cx);
            return;
        };
        let name = paths::file_name(&file);
        let task = cx.background_spawn({
            let (file, text) = (file.clone(), text.clone());
            async move { crate::format::format(&file, &text) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (formatted, tool) = match result {
                    Ok(done) => done,
                    Err(e) => return this.show_notice(e, true, cx),
                };
                // Only if the file is still the one in front, unchanged since formatting began.
                let ed = editor.read(cx);
                if ed.active_file().as_ref() != Some(&file) || ed.active_text(cx).as_ref() != Some(&text) {
                    return this.show_notice(format!("{name} changed while it was being formatted. Format it again."), true, cx);
                }
                if formatted == text {
                    return this.show_notice(format!("{name} is already formatted ({tool})."), false, cx);
                }
                editor.update(cx, |ed, cx| ed.set_active_text(formatted, window, cx));
                let save = bindings::shortcut("saveFile", cx).map(|keys| format!(" Save it with {keys}.")).unwrap_or_default();
                this.show_notice(format!("Formatted {name} with {tool}.{save}"), false, cx);
            });
        })
        .detach();
    }

    /// A message at the bottom of the window for a few seconds (an error for longer); a click closes it.
    fn show_notice(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.notice_seq += 1;
        let seq = self.notice_seq;
        self.notice = Some(Notice { text: text.into(), error });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if error { 10 } else { 4 })).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_seq == seq {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.notice.as_ref()?;
        let tint = if n.error { theme::RED } else { theme::GREEN };
        Some(
            div()
                .id("notice")
                .max_w(px(460.))
                .flex()
                .gap(px(9.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::ca(tint, 0.45))
                .bg(c(theme::RAISED))
                .shadow_lg()
                .text_size(px(12.5))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.notice = None;
                    cx.notify();
                }))
                .child(div().pt(px(1.)).child(ui::icon(if n.error { "icons/circle-alert.svg" } else { "icons/circle-check.svg" }, 15.).text_color(c(tint))))
                .child(div().flex_1().min_w_0().text_color(c(theme::TEXT)).child(n.text.clone()))
                .into_any_element(),
        )
    }

    // ---------- voice: reading aloud and dictation (src/voice.rs) ----------

    fn test_voice(&self) -> serde_json::Value {
        let reading = self.reading.as_ref().map(|r| serde_json::json!({"at": r.at, "of": r.pieces}));
        serde_json::json!({"reading": reading, "lastRead": self.last_read, "dictating": self.dictating.as_ref().map(|d| d.words.clone())})
    }

    /// ⌥⌘R. While reading, stops. Otherwise reads the selection; else, when the editor has the keyboard, its
    /// file from the cursor's line, selecting each line as it is read; else the terminal's last response.
    /// Returns what it reads, as said.
    fn read_aloud(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        if let Some(r) = self.reading.take() {
            r.speaker.stop();
            cx.notify();
            return vec![];
        }
        let editor = self.pane.editor.clone();
        if editor.read(cx).contains_focus(window, cx) {
            if let Some(text) = editor.read(cx).active_selection(cx) {
                return self.read(crate::voice::clean(&text), None, cx);
            }
            if let Some((text, first)) = editor.read(cx).active_text_from_cursor(cx) {
                return self.read(crate::voice::clean(&text), Some((editor, first)), cx);
            }
        }
        let selected = self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).selection_text());
        match selected.filter(|t| !t.trim().is_empty()) {
            Some(text) => self.read(crate::voice::clean(&text), None, cx),
            None => self.read_last_response(cx),
        }
    }

    /// What the active terminal's program wrote after Enter was last pressed (TerminalView::last_response).
    fn read_last_response(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        let text = self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).last_response());
        match text {
            Some(text) => self.read(crate::voice::clean(&text), None, cx),
            None => {
                self.show_notice("Nothing to read yet: run a command or ask something first, or select some text.", false, cx);
                vec![]
            }
        }
    }

    /// Reads `pieces` one after another. With a file, `lines` is its editor and the line the text starts at,
    /// to select each line as it is read.
    fn read(&mut self, pieces: Vec<(usize, String)>, lines: Option<(Entity<EditorArea>, usize)>, cx: &mut Context<Self>) -> Vec<String> {
        if let Some(r) = self.reading.take() {
            r.speaker.stop();
        }
        let said: Vec<String> = pieces.iter().map(|(_, t)| t.clone()).collect();
        self.last_read = said.clone();
        if said.is_empty() {
            self.show_notice("Nothing to read there.", false, cx);
            return said;
        }
        let speaker = crate::voice::Speaker::default();
        let voice = speaker.clone();
        let task = cx.spawn(async move |this, cx| {
            for (i, (line, text)) in pieces.into_iter().enumerate() {
                let going = this
                    .update(cx, |this, cx| {
                        let Some(r) = &mut this.reading else { return false };
                        r.at = i;
                        if let Some((editor, first)) = &lines {
                            editor.update(cx, |ed, cx| ed.select_line(first + line, cx));
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !going {
                    return;
                }
                let voice = voice.clone();
                cx.background_executor().spawn(async move { voice.say(&text) }).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                cx.notify();
            });
        });
        self.reading = Some(Reading { pieces: said.len(), at: 0, paused: false, speaker, _task: task });
        cx.notify();
        said
    }

    fn pause_reading(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reading {
            r.paused = !r.paused;
            r.speaker.pause(r.paused);
            cx.notify();
        }
    }

    fn stop_reading(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.reading.take() {
            r.speaker.stop();
            cx.notify();
        }
    }

    /// Where dictated words would go now: the palette's search box, the editor, or the active terminal.
    fn dictation_target(&self, window: &Window, cx: &App) -> Option<Dictated> {
        if self.palette.as_ref().is_some_and(|p| p.view.read(cx).has_focus(window, cx)) {
            return Some(Dictated::Palette);
        }
        if self.pane.editor.read(cx).contains_focus(window, cx) {
            return Some(Dictated::Editor(self.pane.editor.clone()));
        }
        self.active.and_then(|i| self.terminals.get(i)).cloned().map(Dictated::Terminal)
    }

    /// ⌥⌘V. Turns the microphone on; pressed again, types what was heard where the keyboard was. Never presses
    /// Enter: the words are there to check first.
    fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.dictating {
            if !d.finishing {
                d.finishing = true;
                if let Some(l) = &d.listening {
                    l.finish();
                }
                // If the last words don't come, what was heard so far is typed.
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let _ = this.update_in(cx, |this, window, cx| this.end_dictation(true, window, cx));
                })
                .detach();
                cx.notify();
            }
            return;
        }
        let Some(into) = self.dictation_target(window, cx) else {
            self.show_notice("Nothing to type into: open a terminal or a file first.", false, cx);
            return;
        };
        match crate::voice::ready() {
            Ok(()) => {}
            Err(crate::voice::NotYet::Asking) => {
                self.show_notice("Allow Tern to use the microphone and speech recognition, then press ⌥⌘V again.", false, cx);
                return;
            }
            Err(crate::voice::NotYet::Refused(why)) => {
                self.show_notice(why, true, cx);
                return;
            }
        }
        let (listening, mut heard) = match crate::voice::listen() {
            Ok(l) => l,
            Err(why) => {
                self.show_notice(why, true, cx);
                return;
            }
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(h) = heard.next().await {
                let done = this.update_in(cx, |this, window, cx| this.heard(h, window, cx)).unwrap_or(true);
                if done {
                    break;
                }
            }
        });
        self.dictating = Some(Dictating { into, words: String::new(), finishing: false, listening: Some(listening), _task: task });
        cx.notify();
    }

    /// Words from dictation. True once it has ended.
    fn heard(&mut self, heard: crate::voice::Heard, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::voice::Heard;
        let Some(d) = &mut self.dictating else { return true };
        match heard {
            Heard::Words(words) => {
                d.words = words;
                cx.notify();
                false
            }
            Heard::Done(words) => {
                d.words = words;
                self.end_dictation(true, window, cx);
                true
            }
            Heard::Failed(why) => {
                let heard_some = !d.words.trim().is_empty();
                self.end_dictation(true, window, cx);
                if !heard_some {
                    self.show_notice(format!("Nothing was typed: {why}"), false, cx);
                }
                true
            }
        }
    }

    /// Turns the microphone off and, with `type_words`, types what was heard.
    fn end_dictation(&mut self, type_words: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dictating { into, words, listening, _task, .. }) = self.dictating.take() else { return };
        // It may be the task running this: let it finish rather than cancel it mid-call.
        _task.detach();
        drop(listening);
        let words = words.trim();
        if type_words && !words.is_empty() {
            self.type_dictated(&into, words, window, cx);
        }
        cx.notify();
    }

    fn type_dictated(&mut self, into: &Dictated, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        match into {
            Dictated::Terminal(t) => t.update(cx, |t, _| t.type_text(words)),
            Dictated::Editor(editor) => {
                if !editor.update(cx, |ed, cx| ed.insert_text(words, window, cx)) {
                    self.show_notice("The file closed before the words were typed.", false, cx);
                }
            }
            Dictated::Palette => {
                if let Some(p) = &self.palette {
                    p.view.update(cx, |p, cx| p.type_text(words, window, cx));
                }
            }
        }
    }

    /// Above the notice in the corner: what is being heard or read, with its buttons.
    fn render_voice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = |icon: &'static str, tint: theme::Token, text: String| {
            div()
                .id("voice")
                .max_w(px(460.))
                .flex()
                .items_center()
                .gap(px(9.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::ca(tint, 0.45))
                .bg(c(theme::RAISED))
                .shadow_lg()
                .occlude()
                .text_size(px(12.5))
                .child(ui::icon(icon, 15.).text_color(c(tint)))
                .child(div().flex_1().min_w_0().truncate().text_color(c(theme::TEXT)).child(text))
        };
        if let Some(d) = &self.dictating {
            let text = if d.finishing {
                "Typing what was heard…".to_string()
            } else if d.words.is_empty() {
                "Listening… press ⌥⌘V again to type it".to_string()
            } else {
                d.words.clone()
            };
            return Some(
                bar("icons/mic.svg", theme::RED, text)
                    .child(Button::new("dictate-done").label("Done").small().on_click(cx.listener(|this, _, window, cx| this.dictate(window, cx))))
                    .child(
                        Button::new("dictate-cancel")
                            .label("Cancel")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| this.end_dictation(false, window, cx))),
                    )
                    .into_any_element(),
            );
        }
        let r = self.reading.as_ref()?;
        let text = format!("{} aloud · {} of {}", if r.paused { "Paused reading" } else { "Reading" }, r.at + 1, r.pieces);
        Some(
            bar("icons/volume-2.svg", theme::BLUE, text)
                .child(
                    Button::new("reading-pause")
                        .label(if r.paused { "Resume" } else { "Pause" })
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.pause_reading(cx))),
                )
                .child(Button::new("reading-stop").label("Stop").small().on_click(cx.listener(|this, _, _, cx| this.stop_reading(cx))))
                .into_any_element(),
        )
    }

    /// The update card where no full list on the left holds it: the projects are on top, or collapsed to squares.
    fn render_update(&self, cx: &App) -> Option<Div> {
        if self.settings_open || !(self.projects_on_top(cx) || self.ws.layout.rail_collapsed) {
            return None;
        }
        let card = crate::update::banner(cx)?;
        Some(div().w(px(240.)).rounded(px(8.)).bg(c(theme::RAISED)).shadow_lg().occlude().child(card))
    }

    // ---------- sections: headings that hold projects in the project list ----------

    /// The section a project is filed under.
    fn section_of(&self, project: &Option<String>) -> Option<String> {
        let group = project.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g));
        group.and_then(|g| g.section.clone())
    }

    /// Sections in list order.
    fn sections(&self, cx: &App) -> Vec<Section> {
        let mut ids: Vec<String> = vec![];
        for p in self.projects(cx) {
            if let Some(s) = self.section_of(&p).filter(|s| !ids.contains(s)) {
                ids.push(s);
            }
        }
        ids.iter().filter_map(|id| self.ws.sections.iter().find(|s| &s.id == id).cloned()).collect()
    }

    /// Positions of the terminals of every project in a section.
    fn section_members(&self, sid: &str, cx: &App) -> Vec<usize> {
        (0..self.terminals.len()).filter(|&i| self.section_of(&self.terminals[i].read(cx).state.group).as_deref() == Some(sid)).collect()
    }

    /// A section holds groups: the terminals in no group become one first. Returns the group.
    fn as_group(&mut self, project: Option<String>, cx: &mut Context<Self>) -> String {
        project.unwrap_or_else(|| self.adopt_loose(cx))
    }

    /// File a project under a section, or under none. Returns the project as it is now.
    fn file_project(&mut self, project: Option<String>, sid: Option<String>, cx: &mut Context<Self>) -> Option<String> {
        if sid.is_none() && project.is_none() {
            return None;
        }
        let gid = self.as_group(project, cx);
        if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
            g.section = sid;
        }
        Some(gid)
    }

    /// Start a section with this project in it, and let you name it.
    fn move_to_new_section(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        let gid = self.as_group(project, cx);
        let sid = new_id();
        self.ws.sections.push(Section { id: sid.clone(), name: "New section".into(), collapsed: false });
        self.file_project(Some(gid), Some(sid.clone()), cx);
        self.after_group_change(cx);
        self.later(cx, move |this, window, cx| this.start_rename_section(&sid, window, cx));
    }

    /// File a project under a section, at its end; or under none, just after the section it leaves.
    fn move_to_section(&mut self, project: Option<String>, sid: Option<String>, cx: &mut Context<Self>) {
        let old = self.section_of(&project);
        let project = self.file_project(project, sid.clone(), cx);
        if let Some(sid) = sid.or(old) {
            self.move_projects(&[project], &Target::Section(sid), Side::After, cx);
        }
        self.after_group_change(cx);
    }

    /// Remove the section; its projects stay where they are.
    fn remove_section(&mut self, sid: &str, cx: &mut Context<Self>) {
        for g in self.ws.groups.iter_mut().filter(|g| g.section.as_deref() == Some(sid)) {
            g.section = None;
        }
        self.after_group_change(cx);
    }

    fn toggle_section(&mut self, sid: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.ws.sections.iter_mut().find(|s| s.id == sid) {
            s.collapsed = !s.collapsed;
        }
        self.save(cx);
        cx.notify();
    }

    fn start_rename_section(&mut self, sid: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.ws.sections.iter().find(|s| s.id == sid).map(|s| s.name.clone()) else { return };
        let input = self.rename_input(name, window, cx);
        self.rename = Some(Rename::Section(sid.to_string(), input));
        cx.notify();
    }

    // ---------- dragging in the project list and the tab bar ----------

    /// Whether `dragged` can be dropped on `target`, and where: `frac` is how far along the row
    /// (down a row on the left, across a tab or a project on top) the pointer is.
    fn drop_side(&self, dragged: &Dragged, target: &Target, frac: f32, cx: &App) -> Option<Side> {
        let half = if frac < 0.5 { Side::Before } else { Side::After };
        let group_of = |id: &str| self.term_ix(id, cx).and_then(|i| self.terminals[i].read(cx).state.group.clone());
        match (dragged, target) {
            (_, Target::End) => Some(Side::After),
            // A project next to another (joining its section) or into a section.
            (Dragged::Project(p), Target::Project(q)) => (p != q).then_some(half),
            (Dragged::Project(_), Target::Section(_)) => Some(Side::Into),
            // A section next to another, or next to a project in no section.
            (Dragged::Section(s), Target::Section(t)) => (s != t).then_some(half),
            (Dragged::Section(_), Target::Project(q)) => self.section_of(q).is_none().then_some(half),
            // A tab next to another, or into another project.
            (Dragged::Term(id), Target::Term(t)) => (id != t).then_some(half),
            (Dragged::Term(id), Target::Project(q)) => (group_of(id) != *q).then_some(Side::Into),
            _ => None,
        }
    }

    /// Where the dragged item would go in the project list (`rail`) or among the tabs, with the
    /// pointer where `e` says. Past the list's last row is `Target::End`; on the gap between two
    /// rows the last answer stays.
    fn drop_at(&self, rail: bool, e: &DragMoveEvent<Dragged>, cx: &App) -> DropAt {
        let (rows, scroll, kept, across) = if rail {
            (&self.rail_rows, &self.rail_scroll, &self.rail_drop, self.projects_on_top(cx))
        } else {
            (&self.tab_rows, &self.tab_scroll, &self.tab_drop, true)
        };
        let (dragged, pos) = (e.drag(cx), e.event.position);
        if !e.bounds.contains(&pos) {
            return None;
        }
        let off = scroll.offset();
        let along = |p: Point<Pixels>| f32::from(if across { p.x } else { p.y });
        let mut last_end = f32::MIN;
        for (i, target) in rows.iter().enumerate() {
            let Some(b) = scroll.bounds_for_item(i) else { continue };
            let (start, size) = (along(b.origin + off), f32::from(if across { b.size.width } else { b.size.height }));
            let at = along(pos);
            if at >= start && at < start + size {
                return self.drop_side(dragged, target, (at - start) / size.max(1.), cx).map(|side| (target.clone(), side));
            }
            last_end = last_end.max(start + size);
        }
        if rail && along(pos) >= last_end {
            return self.drop_side(dragged, &Target::End, 1., cx).map(|side| (Target::End, side));
        }
        kept.clone()
    }

    /// The pointer moved while dragging: update the mark in the project list or the tab bar.
    fn drag_over(&mut self, rail: bool, e: &DragMoveEvent<Dragged>, cx: &mut Context<Self>) {
        let at = self.drop_at(rail, e, cx);
        let shown = if rail { &mut self.rail_drop } else { &mut self.tab_drop };
        if at != *shown {
            *shown = at;
            cx.notify();
        }
    }

    /// Drop a dragged project, section or terminal where `at` says.
    fn drop_dragged(&mut self, dragged: Dragged, at: DropAt, cx: &mut Context<Self>) {
        let Some((target, side)) = at else { return };
        self.reorder(cx); // the positions below assume a tidy list
        match dragged {
            Dragged::Project(p) => {
                // A project joins the section of what it is put next to.
                let sid = match &target {
                    Target::Project(q) => self.section_of(q),
                    Target::Section(s) => Some(s.clone()),
                    Target::Term(_) | Target::End => None,
                };
                let p = if self.section_of(&p) == sid { p } else { self.file_project(p, sid, cx) };
                self.move_projects(&[p], &target, side, cx);
            }
            Dragged::Section(sid) => {
                let moving: Vec<Option<String>> = self.projects(cx).into_iter().filter(|p| self.section_of(p).as_ref() == Some(&sid)).collect();
                self.move_projects(&moving, &target, side, cx);
            }
            Dragged::Term(id) => self.drop_tab(id, &target, side, cx),
        }
        self.after_group_change(cx);
    }

    /// Put projects (in list order) beside what `target` shows: before its first project or after its
    /// last, or at the end of the list.
    fn move_projects(&mut self, moving: &[Option<String>], target: &Target, side: Side, cx: &App) {
        let order = self.projects(cx);
        let places = |of: &dyn Fn(&Option<String>) -> bool| -> Vec<usize> { (0..order.len()).filter(|&i| of(&order[i])).collect() };
        let moved = places(&|p| moving.contains(p));
        let beside = places(&|p| {
            !moving.contains(p)
                && match target {
                    Target::Project(q) => p == q,
                    Target::Section(s) => self.section_of(p).as_ref() == Some(s),
                    Target::Term(_) | Target::End => false,
                }
        });
        let to = match side {
            Side::Before => beside.first().map(|&i| (i, false)),
            Side::After | Side::Into => beside.last().map(|&i| (i, true)),
        };
        if to.is_some() || *target == Target::End {
            let order: Vec<Option<String>> = arrange::move_to(order.len(), &moved, to).into_iter().map(|i| order[i].clone()).collect();
            self.set_project_order(&order, cx);
        }
    }

    /// Drop a terminal's tab beside another tab, on a project, or past the end of the project list,
    /// where it becomes a project of its own.
    fn drop_tab(&mut self, id: String, target: &Target, side: Side, cx: &mut Context<Self>) {
        let Some(ix) = self.term_ix(&id, cx) else { return };
        let current = self.terminals[ix].read(cx).state.group.clone();
        let group = match target {
            Target::Term(t) => self.term_ix(t, cx).and_then(|i| self.terminals[i].read(cx).state.group.clone()),
            Target::Project(q) => q.clone(),
            // Tabs aren't dropped on sections (see `drop_side`).
            Target::Section(_) => return,
            Target::End => {
                if current.is_some() && self.project_members(&current, cx).len() == 1 {
                    self.file_project(current.clone(), None, cx)
                } else {
                    let root = self.terminals[ix].read(cx).root();
                    Some(self.create_group(paths::file_name(&root), root))
                }
            }
        };
        // Where it goes among the terminals, read before it changes project: a project with none keeps
        // its place in the list.
        let to = match (target, side) {
            (Target::Term(t), Side::Before) => self.term_ix(t, cx).map(|i| (i, false)),
            (Target::Term(t), _) => self.term_ix(t, cx).map(|i| (i, true)),
            (Target::Project(q), _) => self.joins_at(q, cx),
            (Target::Section(_) | Target::End, _) => None,
        };
        if group != current {
            self.terminals[ix].update(cx, |t, _| t.state.group = group.clone());
            if self.active == Some(ix) {
                self.recent_tab.insert(group.clone(), id);
            }
        }
        self.apply_order(arrange::move_to(self.terminals.len(), &[ix], to));
        if *target == Target::End {
            self.move_projects(&[group], target, side, cx);
        }
    }

    // ---------- actions ----------

    fn on_new_project(&mut self, _: &NewProject, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Add project".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.add_project(dir, cx));
            }
        })
        .detach();
    }

    fn on_new_terminal(&mut self, _: &NewTerminal, _: &mut Window, cx: &mut Context<Self>) {
        // A new terminal opens in the same folder and the same project as the active one.
        let dir = self.current_dir(cx);
        let group = self.shown_project(cx).flatten();
        self.new_terminal_in(dir, group, cx);
    }

    fn on_new_terminal_in_folder(&mut self, _: &NewTerminalInFolder, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open terminal".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.new_terminal_at(dir, cx));
            }
        })
        .detach();
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        // ⌘W on the Settings page closes the page, not the terminal hidden behind it.
        if self.settings_open {
            self.close_settings(window, cx);
            return;
        }
        let editor = self.pane.editor.clone();
        let editor_focused = editor.read(cx).contains_focus(window, cx);
        if editor_focused && !editor.read(cx).is_empty() {
            editor.update(cx, |ed, cx| ed.close_active(window, cx));
        } else if let Some(ix) = self.active {
            self.close_terminal(ix, window, cx);
        } else if !editor.read(cx).is_empty() {
            editor.update(cx, |ed, cx| ed.close_active(window, cx));
        } else if self.terminals.is_empty() {
            // Not while another project has terminals: this one only has nothing left to close.
            self.close_window(window, cx);
        }
    }

    fn on_close_window(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window(window, cx);
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_close(window, cx) {
            app::close_window(window.window_handle(), cx);
        }
    }

    /// Save state, and ask first when files have unsaved changes. Returns whether to close now.
    fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_now(cx);
        let dirty = self.dirty_names(cx);
        if dirty.is_empty() {
            app::forget_window(window.window_handle(), cx);
            return true;
        }
        let message = if dirty.len() == 1 { format!("{} has unsaved changes.", dirty[0]) } else { format!("{} files have unsaved changes.", dirty.len()) };
        let answer =
            window.prompt(PromptLevel::Warning, &message, Some("Close the window anyway? Your changes will be lost."), &["Close without saving", "Cancel"], cx);
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| app::close_window(handle, cx));
            }
        })
        .detach();
        false
    }

    pub fn unsaved_count(&self, cx: &App) -> usize {
        self.dirty_names(cx).len()
    }

    /// Files with unsaved changes, in every project.
    fn dirty_names(&self, cx: &App) -> Vec<String> {
        self.panes().flat_map(|(_, pane)| pane.editor.read(cx).dirty_names()).collect()
    }

    /// Open a file from the `tern` command.
    pub fn open_path(&mut self, path: PathBuf, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let path = paths::resolve(std::path::Path::new("/"), &path.to_string_lossy(), &paths::home());
        self.pane.editor.update(cx, |ed, cx| ed.open(path, line.map(|l| (l, 1)), true, window, cx));
    }

    // ---------- the Settings page ----------

    /// Show the Settings page in place of the terminals (⌘, or the gear under the terminal list).
    pub fn open_settings_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = match &self.settings_page {
            Some(p) => p.clone(),
            None => {
                let page = cx.new(SettingsPage::new);
                self._subs.push(cx.subscribe_in(&page, window, |this, _, e: &SettingsEvent, window, cx| match e {
                    SettingsEvent::Close => this.close_settings(window, cx),
                    SettingsEvent::OpenFile(path) => {
                        let path = path.clone();
                        this.close_settings(window, cx);
                        this.pane.editor.update(cx, |ed, cx| ed.open(path, None, true, window, cx));
                    }
                }));
                self.settings_page = Some(page.clone());
                page
            }
        };
        let width = self.ws.layout.rail_width;
        page.update(cx, |p, _| p.nav_width = width);
        self.settings_open = true;
        self.pane.editor.update(cx, |ed, cx| ed.hide(window, cx));
        window.focus(&page.focus_handle(cx), cx);
        cx.notify();
    }

    /// Back to the terminals.
    pub fn show_settings_section(&mut self, section: crate::settings_page::Section, cx: &mut Context<Self>) {
        if let Some(page) = &self.settings_page {
            page.update(cx, |p, cx| p.set_section(section, cx));
        }
    }

    /// The programs running in this window's terminals.
    pub fn running_programs(&self, cx: &App) -> Vec<String> {
        self.terminals.iter().filter_map(|t| t.read(cx).info.process.clone()).collect()
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_open {
            return;
        }
        self.leave_settings(cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Something else wants the screen (a new terminal, a panel, a file): leave the Settings page.
    fn leave_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            if let Some(page) = &self.settings_page {
                page.update(cx, |p, cx| p.stop_choosing(cx));
            }
            cx.notify();
        }
    }

    // ---------- test hooks (used by the control socket when TERN_TEST=1) ----------

    pub fn test_state(&self, cx: &App) -> serde_json::Value {
        let terminals: Vec<_> = self
            .terminals
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let t = t.read(cx);
                let (suggestions, suggested) = t.suggestions();
                serde_json::json!({
                    "id": t.state.id, "name": t.display_name(), "cwd": t.info.cwd, "project": t.root(), "branch": t.info.branch,
                    "color": t.state.color, "group": t.state.group,
                    "process": t.info.process, "status": format!("{:?}", t.status), "active": self.active == Some(i), "screen": t.screen_text(), "selection": t.selection_text(), "grid": t.grid_layout(), "link": t.link_text(), "lookingForLink": t.is_looking(),
                    "suggestions": suggestions, "suggested": suggested,
                })
            })
            .collect();
        let editor = self.pane.editor.clone();
        let ed = editor.read(cx);
        // The active terminal's repository's panel.
        let git = self.pane.git.read(cx).test_panel(None, cx);
        let mut state = serde_json::json!({
            "id": self.ws.id, "name": self.ws.name, "terminals": terminals,
            "groups": self.ws.groups.iter().map(|g| serde_json::json!({"id": g.id, "name": g.name, "color": g.color, "folder": g.folder})).collect::<Vec<_>>(),
            "projects": self.projects(cx).iter().map(|p| serde_json::json!({
                "group": p, "name": self.project_name(p, cx), "count": self.project_members(p, cx).len(),
                "dots": self.tally(&self.project_members(p, cx), cx).0.iter().filter(|(_, n)| *n > 0).map(|(s, n)| format!("{n} {s:?}")).collect::<Vec<_>>().join(", "),
                "hue": format!("#{:06x}", self.project_hue_rgb(p)),
                "active": self.shown_project(cx).as_ref() == Some(p),
                "section": self.section_of(p).and_then(|s| self.ws.sections.iter().find(|x| x.id == s)).map(|s| s.name.clone()),
            })).collect::<Vec<_>>(),
            "sections": self.sections(cx).iter().map(|s| serde_json::json!({"id": s.id, "name": s.name, "collapsed": s.collapsed})).collect::<Vec<_>>(),
            // Rows of the project list and the tab bar's tabs where they were last drawn, for drags.
            "rail": self.test_rects(&self.rail_rows, &self.rail_scroll, cx),
            "tabRects": self.test_rects(&self.tab_rows, &self.tab_scroll, cx),
            "projectsOnTop": self.projects_on_top(cx),
            "tabBar": self.shown_members(cx).iter().map(|&i| self.terminals[i].read(cx).tab_name()).collect::<Vec<_>>(),
            "workspaces": self.workspaces,
            "workspace": self.shown_workspace(cx).and_then(|sid| self.section_name(&sid)),
            "repos": self.pane.git.read(cx).test_state(cx),
            "renaming": match &self.rename {
                Some(Rename::Terminal(..)) => "terminal",
                Some(Rename::Group(..)) => "group",
                Some(Rename::Section(..)) => "section",
                Some(Rename::Workspace(..)) => "workspace",
                None => "",
            },
            "panel": self.pane.panel, "gitCount": self.git_count, "panes": 1 + self.away.len(),
            "files": self.pane.explorer.read(cx).row_names(), "selected": self.pane.explorer.read(cx).selected(), "createIn": self.pane.explorer.read(cx).create_dir(),
            "git": git.as_ref().map(|g| g.read(cx).file_names()).unwrap_or_default(),
            "gitRows": git.as_ref().map(|g| g.read(cx).test_rows()).unwrap_or_default(),
            "gitInfo": git.as_ref().map(|g| g.read(cx).test_info(cx)), "branch": self.branch.read(cx).test_state(),
            "tabs": ed.tab_names(), "activeText": ed.active_text(cx), "activeDirty": ed.active_dirty(), "activePatch": ed.active_patch(), "rendered": ed.test_rendered(cx), "activeCursor": ed.active_cursor(cx), "preview": ed.preview_file(),
            // The accent as last drawn (a window sets it as it starts drawing).
            "accent": format!("#{:06x}", theme::hex(theme::AMBER)),
            "settingsPage": if self.settings_open { self.settings_page.as_ref().map(|p| p.read(cx).section().key()) } else { None },
            "bindings": self.settings_page.as_ref().filter(|_| self.settings_open).and_then(|p| p.read(cx).test_bindings(cx)),
            "palette": self.palette.as_ref().map(|p| p.view.read(cx).test_state(cx)),
            "railCollapsed": self.ws.layout.rail_collapsed,
            "remote": self.remote.is_some(),
            "notice": self.notice.as_ref().map(|n| serde_json::json!({"text": n.text, "error": n.error})),
            "voice": self.test_voice(),
        });
        // Set apart: the macro takes no more keys than it has above.
        state["emptyScreen"] = self.empty_text(cx).into();
        state["definition"] = ed.test_definition();
        state["conflict"] = ed.test_conflict(cx).unwrap_or_default();
        state
    }

    /// Each row's kind, name and bounds in the window (for tests that drag rows about).
    fn test_rects(&self, rows: &[Target], scroll: &ScrollHandle, cx: &App) -> serde_json::Value {
        let off = scroll.offset();
        let rects: Vec<serde_json::Value> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let b = scroll.bounds_for_item(i)?;
                let (kind, name) = match t {
                    Target::Project(p) => ("project", self.project_name(p, cx)),
                    Target::Section(s) => ("section", self.ws.sections.iter().find(|x| &x.id == s).map(|x| x.name.clone()).unwrap_or_default()),
                    Target::Term(id) => ("term", self.term_ix(id, cx).map(|i| self.terminals[i].read(cx).tab_name()).unwrap_or_default()),
                    Target::End => ("end", String::new()),
                };
                let o = b.origin + off;
                Some(serde_json::json!({"kind": kind, "name": name, "x": f32::from(o.x), "y": f32::from(o.y), "w": f32::from(b.size.width), "h": f32::from(b.size.height)}))
            })
            .collect();
        serde_json::Value::Array(rects)
    }

    pub fn test_command(&mut self, req: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> serde_json::Value {
        let ok = serde_json::json!({"ok": true});
        match req["cmd"].as_str().unwrap_or("") {
            // Reading aloud says nothing under tests; dictation takes its words from `text`, as if heard.
            "voice" => match req["op"].as_str().unwrap_or("") {
                "read" => serde_json::json!({"read": self.read_aloud(window, cx)}),
                "read_last" => serde_json::json!({"read": self.read_last_response(cx)}),
                "dictate" => {
                    let text = req["text"].as_str().unwrap_or("");
                    match self.dictation_target(window, cx) {
                        Some(into) => {
                            self.type_dictated(&into, text, window, cx);
                            ok
                        }
                        None => serde_json::json!({"error": "nothing takes text"}),
                    }
                }
                _ => serde_json::json!({"error": "unknown voice op"}),
            },
            "type" => {
                let text = req["text"].as_str().unwrap_or("").to_string();
                match self.active.and_then(|i| self.terminals.get(i)).cloned() {
                    Some(t) => {
                        t.update(cx, |t, _| t.type_text(&text));
                        ok
                    }
                    None => serde_json::json!({"error": "no terminal"}),
                }
            }
            "tab" => {
                // Tab menu operations, by terminal index.
                let ix = req["index"].as_u64().unwrap_or(0) as usize;
                let Some(id) = self.terminals.get(ix).map(|t| t.read(cx).state.id.clone()) else { return serde_json::json!({"error": "no such terminal"}) };
                let gid = self.terminals[ix].read(cx).state.group.clone();
                let value = req["value"].as_str().map(String::from);
                match req["op"].as_str().unwrap_or("") {
                    "color" => self.set_tab_color(&id, value, cx),
                    "copy_path" => self.copy_path(&id, cx),
                    "rename" => self.rename_terminal_by_id(&id, cx),
                    "group_project" => self.group_project(&id, cx),
                    "new_group" => self.move_to_new_group(&id, cx),
                    "move" => self.move_to_group(&id, value, cx),
                    "group_color" => gid.iter().for_each(|g| self.set_group_color(g, value.clone(), cx)),
                    "new_in_group" => gid.iter().for_each(|g| self.new_terminal_in_group(g, cx)),
                    _ => return serde_json::json!({"error": "unknown tab op"}),
                }
                ok
            }
            "project" => {
                // Projects: "new" (a folder, as ⌘N adds one); by place in the list, "select", "rename",
                // "color" (value), "copy_path" and "new_terminal", as the project's row and its menu do.
                match req["op"].as_str().unwrap_or("") {
                    "new" => match req["path"].as_str() {
                        Some(p) => self.add_project(PathBuf::from(p), cx),
                        None => return serde_json::json!({"error": "path missing"}),
                    },
                    op @ ("select" | "rename" | "color" | "copy_path" | "new_terminal" | "new_section" | "to_section" | "close" | "close_terminals") => {
                        // As the project's row and its menu do. "to_section" takes a section's place in
                        // the list as value, or null for none.
                        let ix = req["index"].as_u64().unwrap_or(0) as usize;
                        let Some(p) = self.projects(cx).get(ix).cloned() else { return serde_json::json!({"error": "no such project"}) };
                        match op {
                            "select" => self.select_project(p, window, cx),
                            "rename" => self.rename_project(p, cx),
                            "color" => self.color_project(p, req["value"].as_str().map(String::from), cx),
                            "copy_path" => self.copy_project_path(&p, cx),
                            "new_section" => self.move_to_new_section(p, cx),
                            "close" | "close_terminals" => self.close_project(p, op == "close", window, cx),
                            "to_section" => {
                                let sid = req["value"].as_u64().and_then(|n| self.sections(cx).get(n as usize).map(|s| s.id.clone()));
                                self.move_to_section(p, sid, cx);
                            }
                            _ => self.new_terminal_in_project(p, cx),
                        }
                    }
                    op @ ("toggle_section" | "rename_section" | "remove_section" | "select_section") => {
                        // As a section's header, its chevron and its menu do, by its place in the list.
                        let ix = req["section"].as_u64().unwrap_or(0) as usize;
                        let Some(sid) = self.sections(cx).get(ix).map(|s| s.id.clone()) else { return serde_json::json!({"error": "no such section"}) };
                        match op {
                            "toggle_section" => self.toggle_section(&sid, cx),
                            "rename_section" => self.start_rename_section(&sid, window, cx),
                            "select_section" => self.select_workspace(&sid, window, cx),
                            _ => self.remove_section(&sid, cx),
                        }
                    }
                    _ => return serde_json::json!({"error": "unknown project op"}),
                }
                ok
            }
            // The command palette and quick open: "open" ("commands" or "open"), "query" (as if typed), "close".
            "palette" => {
                match req["op"].as_str().unwrap_or("") {
                    "open" => {
                        let mode = if req["value"] == "open" { PaletteMode::Open } else { PaletteMode::Commands };
                        if self.palette.as_ref().is_none_or(|p| p.view.read(cx).mode() != mode) {
                            self.open_palette(mode, window, cx);
                        }
                    }
                    "query" => {
                        let q = req["value"].as_str().unwrap_or("").to_string();
                        if let Some(p) = &self.palette {
                            p.view.update(cx, |p, cx| p.test_set_query(q, window, cx));
                        }
                    }
                    "close" => self.close_palette(window, cx),
                    "focus" => {}
                    _ => return serde_json::json!({"error": "unknown palette op"}),
                }
                serde_json::json!({"ok": true, "focused": self.palette.as_ref().map(|p| p.view.read(cx).has_focus(window, cx))})
            }
            "settings_page" => {
                // The Settings page: "open", "close", or one of SettingsPage::test_op's.
                let op = req["op"].as_str().unwrap_or("").to_string();
                let arg = req["value"].clone();
                match op.as_str() {
                    "open" => self.open_settings_page(window, cx),
                    "close" => self.close_settings(window, cx),
                    _ => match self.settings_page.clone() {
                        Some(p) => p.update(cx, |p, cx| p.test_op(&op, &arg, window, cx)),
                        None => return serde_json::json!({"error": "the settings page is not open"}),
                    },
                }
                ok
            }
            "editor_save_as" => {
                // Saves the active untitled file to `path`, as Save's dialog would.
                let path = PathBuf::from(req["path"].as_str().unwrap_or(""));
                let saved = self.pane.editor.update(cx, |ed, cx| ed.save_active_to(path, window, cx));
                serde_json::json!({"ok": saved})
            }
            "editor_bounds" => {
                // Where `len` characters of the active file are in the window, from `line` and `column` (counted from 1).
                let number = |key: &str| req[key].as_u64().unwrap_or(1) as u32;
                let bounds = self.pane.editor.read(cx).test_text_bounds(number("line"), number("column"), number("len") as usize, cx);
                match bounds {
                    Some(b) => {
                        serde_json::json!({"x": f32::from(b.origin.x), "y": f32::from(b.origin.y), "w": f32::from(b.size.width), "h": f32::from(b.size.height)})
                    }
                    None => serde_json::json!({"error": "that text is not on screen"}),
                }
            }
            "editor_set" => {
                let text = req["text"].as_str().unwrap_or("").to_string();
                self.pane.editor.update(cx, |ed, cx| ed.set_active_text(text, window, cx));
                ok
            }
            "git_open" => {
                let name = req["path"].as_str().unwrap_or("");
                let base = match req["staged"].as_bool() {
                    Some(true) => DiffBase::Staged,
                    Some(false) => DiffBase::Unstaged,
                    None => DiffBase::All,
                };
                match self.pane.git.read(cx).find(name, cx) {
                    // As a click on its row: a file in conflict shows its conflicts.
                    Some((root, file)) if file.kind == crate::git::Kind::Conflict && req["staged"].is_null() => {
                        self.pane.editor.update(cx, |ed, cx| ed.open_conflict(root, file.path, cx));
                        ok
                    }
                    Some((root, file)) => {
                        self.pane.editor.update(cx, |ed, cx| ed.open_diff(root, file, base, cx));
                        ok
                    }
                    None => serde_json::json!({"error": "no such changed file"}),
                }
            }
            "conflict" => {
                // The open conflict tab: see EditorArea::test_conflict_op.
                let op = req["op"].as_str().unwrap_or("").to_string();
                let done = self.pane.editor.update(cx, |ed, cx| ed.test_conflict_op(&op, req, window, cx));
                serde_json::json!({"ok": done})
            }
            "git" => {
                // The Git panel: see Repos::test_op and GitPanel::test_op. In a workspace, "repo" is a
                // repository's place in it; without it, the active terminal's.
                let op = req["op"].as_str().unwrap_or("").to_string();
                let arg = req["value"].clone();
                let repo = req["repo"].as_u64().map(|n| n as usize);
                self.pane.git.update(cx, |g, cx| g.test_op(repo, &op, &arg, window, cx));
                ok
            }
            "branch" => {
                // The branch button: "open" (true/false) or "switch" (name).
                let name = req["value"].as_str().unwrap_or("").to_string();
                match req["op"].as_str().unwrap_or("") {
                    "open" => {
                        let open = req["value"].as_bool().unwrap_or(true);
                        self.branch.update(cx, |b, cx| b.set_open(open, window, cx));
                    }
                    "switch" => self.branch.update(cx, |b, cx| b.test_switch(&name, cx)),
                    _ => return serde_json::json!({"error": "unknown branch op"}),
                }
                ok
            }
            "explorer" => {
                // The file browser: "search" (text), "new_file" / "new_folder" (dir, default where the
                // header's buttons create), "name" (text), "terminal" (dir, as a folder's "Open a
                // terminal here").
                // "reveal" (path) shows a file or folder in the tree, opening the panel.
                if req["op"] == "reveal" {
                    let shown = self.reveal_in_files(std::path::Path::new(req["path"].as_str().unwrap_or("")), window, cx);
                    return serde_json::json!({"ok": shown});
                }
                let text = req["text"].as_str().unwrap_or("").to_string();
                let dir = req["dir"].as_str().map(PathBuf::from);
                let op = req["op"].as_str().unwrap_or("").to_string();
                self.pane.explorer.update(cx, |ex, cx| match op.as_str() {
                    "search" => ex.set_search_text(&text, window, cx),
                    // With no folder, as the header's buttons: in the selected folder.
                    "new_file" | "new_folder" => match dir {
                        Some(dir) => ex.start_create(dir, op == "new_folder", window, cx),
                        None => ex.create_here(op == "new_folder", window, cx),
                    },
                    "name" => ex.set_create_name(&text, window, cx),
                    "terminal" => dir.into_iter().for_each(|d| cx.emit(ExplorerEvent::NewTerminal(d))),
                    _ => {}
                });
                ok
            }
            "action" => {
                // Handlers are called directly: GPUI routes dispatched actions through the last
                // drawn frame, which a background test window may not have refreshed.
                let name = req["name"].as_str().unwrap_or("");
                match name {
                    "new_terminal" => self.on_new_terminal(&NewTerminal, window, cx),
                    "read_aloud" => {
                        self.read_aloud(window, cx);
                    }
                    "pause_reading" => self.pause_reading(cx),
                    // The real thing, microphone and all: for trying by hand in a built app.
                    "dictate" => self.dictate(window, cx),
                    // New terminal in folder, with `path` as the folder its picker would return.
                    "new_terminal_in_folder" => self.new_terminal_at(PathBuf::from(req["path"].as_str().unwrap_or("")), cx),
                    "new_text_file" => self.on_new_text_file(&NewTextFile, window, cx),
                    "toggle_files" => self.toggle_panel(Panel::Files, window, cx),
                    "toggle_git" => self.toggle_panel(Panel::Git, window, cx),
                    "toggle_remote" => self.toggle_remote(window, cx),
                    "save" => self.on_save(&SaveFile, window, cx),
                    "close_tab" => self.on_close_tab(&CloseTab, window, cx),
                    "next_terminal" => self.cycle(1, window, cx),
                    "prev_terminal" => self.cycle(-1, window, cx),
                    "close_terminal" => {
                        // As ⌘W in a terminal (the editor may have focus in a test window).
                        if let Some(ix) = self.active {
                            self.close_terminal(ix, window, cx);
                        }
                    }
                    "focus_terminal" => self.focus_terminal(&FocusTerminal, window, cx),
                    "format_document" => self.format_document(window, cx),
                    "go_to_definition" => self.pane.editor.update(cx, |ed, cx| ed.go_to_definition(window, cx)),
                    "toggle_sidebar" => self.toggle_sidebar(window, cx),
                    "toggle_full_screen" => window.toggle_fullscreen(),
                    _ => match (name.strip_prefix("select_terminal:"), name.strip_prefix("select_nth:")) {
                        (Some(n), _) if n.parse::<usize>().is_ok() => self.activate(n.parse().unwrap_or(0), window, cx),
                        (_, Some(n)) if n.parse::<usize>().is_ok() => self.select_nth(n.parse().unwrap_or(0), window, cx),
                        _ => return serde_json::json!({"error": "unknown action"}),
                    },
                }
                ok
            }
            _ => serde_json::json!({"error": "unknown command"}),
        }
    }

    fn on_save(&mut self, _: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        self.pane.editor.update(cx, |ed, cx| ed.save_active(window, cx));
        // Saving settings.json here applies it at once.
        settings::check_file_now(cx);
    }

    /// Slide the Remote Access panel in, or take it away.
    fn toggle_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            return self.close_remote(window, cx);
        }
        let panel = cx.new(RemotePanel::new);
        let sub = cx.subscribe_in(&panel, window, |this, _, e: &RemoteEvent, window, cx| match e {
            RemoteEvent::Close => this.close_remote(window, cx),
        });
        window.focus(&panel.focus_handle(cx), cx);
        self.remote = Some((panel, sub));
        cx.notify();
    }

    fn close_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((panel, _)) = self.remote.take() else { return };
        // Back to the terminal, unless you are typing somewhere else by now.
        if panel.focus_handle(cx).contains_focused(window, cx) {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        // Each project has its own side panel open, or none.
        let open = if self.pane.panel == Some(panel) { None } else { Some(panel) };
        self.pane.panel = open;
        self.pane.git.update(cx, |g, cx| g.set_visible(open == Some(Panel::Git), cx));
        match open {
            Some(Panel::Files) => self.pane.explorer.update(cx, |ex, cx| ex.refresh(cx)),
            Some(Panel::Git) => self.pane.git.update(cx, |g, cx| g.refresh(cx)),
            None => self.focus_active(window, cx),
        }
        self.save(cx);
        cx.notify();
    }

    /// Show `path` in the file browser, opening its panel. False when it is outside the folders the
    /// browser shows: there is no row for it, so nothing changes.
    fn reveal_in_files(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.pane.explorer.update(cx, |ex, cx| ex.reveal(path, window, cx)) {
            return false;
        }
        self.leave_settings(cx);
        if self.pane.panel != Some(Panel::Files) {
            self.pane.panel = Some(Panel::Files);
            self.pane.git.update(cx, |g, cx| g.set_visible(false, cx));
            self.save(cx);
        }
        cx.notify();
        true
    }

    fn focus_terminal(&mut self, _: &FocusTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.focus_active(window, cx);
    }

    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let list = self.shown_members(cx);
        if list.len() < 2 {
            return;
        }
        let pos = self.active.and_then(|a| list.iter().position(|&i| i == a)).unwrap_or(0);
        let ix = list[(pos as isize + step).rem_euclid(list.len() as isize) as usize];
        self.activate(ix, window, cx);
    }

    fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        cx.global_mut::<Settings>().font_size = size.clamp(9., 28.);
        cx.refresh_windows();
    }

    fn start_rename_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.rename_input(self.ws.name.clone(), window, cx);
        self.rename = Some(Rename::Workspace(input));
        cx.notify();
    }

    fn start_rename_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.terminals.get(ix) else { return };
        let (id, name) = {
            let t = term.read(cx);
            (t.state.id.clone(), t.tab_name())
        };
        let input = self.rename_input(name, window, cx);
        self.rename = Some(Rename::Terminal(id, input));
        cx.notify();
    }

    fn rename_input(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        input.update(cx, |s, cx| s.focus(window, cx));
        self._subs.push(cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_rename(window, cx),
            _ => {}
        }));
        input
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else { return };
        match rename {
            Rename::Workspace(input) => {
                let name = input.read(cx).value().trim().to_string();
                if !name.is_empty() {
                    self.ws.name = name.clone();
                    window.set_window_title(&name);
                }
            }
            Rename::Group(gid, input) => {
                let name = input.read(cx).value().trim().to_string();
                if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid)
                    && !name.is_empty()
                {
                    g.name = name;
                }
            }
            Rename::Section(sid, input) => {
                let name = input.read(cx).value().trim().to_string();
                if let Some(s) = self.ws.sections.iter_mut().find(|s| s.id == sid)
                    && !name.is_empty()
                {
                    s.name = name;
                    // A shown workspace's panels are titled with its name.
                    self.sync_panels(window, cx);
                }
            }
            Rename::Terminal(id, input) => {
                let name = input.read(cx).value().trim().to_string();
                if let Some(term) = self.terminals.iter().find(|t| t.read(cx).state.id == id).cloned() {
                    term.update(cx, |t, _| {
                        // Giving it an automatic name again (its project's, or on a tab its folder's)
                        // goes back to following the folder.
                        let auto = [paths::file_name(&t.root()), paths::file_name(&t.info.cwd)];
                        t.state.title = (!name.is_empty() && !auto.contains(&name)).then_some(name);
                    });
                }
            }
        }
        self.focus_active(window, cx);
        self.save(cx);
        cx.notify();
    }

    // ---------- saving ----------

    fn snapshot(&mut self, cx: &mut Context<Self>) -> Workspace {
        let terminals: Vec<TerminalState> =
            self.terminals.iter().map(|t| t.update(cx, |t, _| TerminalState { cwd: t.saved_cwd(), ..t.state.clone() })).collect();
        let mut ws = self.ws.clone();
        ws.folder = terminals.first().map(|t| t.project.clone()).unwrap_or(ws.folder);
        ws.active_terminal_id = self.active.and_then(|i| terminals.get(i)).map(|t| t.id.clone());
        // Each project's (and workspace's) files and panel. One that is gone is left to
        // match_panes, which hands its files on; one not shown since start keeps what was saved.
        let live: HashSet<Owner> = self.owners(cx).map(|(_, owner)| owner).collect();
        // What is on screen when no terminal is.
        ws.shown = Some(&self.shown).filter(|o| self.active.is_none() && live.contains(*o)).map(Owner::key);
        for (owner, pane) in self.panes().filter(|(k, _)| live.contains(*k)) {
            let view = pane.view(cx);
            if view.is_empty() {
                ws.projects.remove(&owner.key());
            } else {
                ws.projects.insert(owner.key(), view);
            }
        }
        // The shown project's also where older versions look.
        let shown = self.pane.view(cx);
        ws.open_files = shown.open_files;
        ws.active_file = shown.active_file;
        ws.layout.panel = shown.panel;
        ws.terminals = terminals;
        ws
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.started {
            return;
        }
        let ws = self.snapshot(cx);
        self.ws = ws.clone();
        app::put_workspace(ws, cx);
    }

    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        app::save_now(cx);
    }

    // ---------- drawing ----------

    /// The title bar's button that collapses the list on the left to its squares and expands it again.
    fn sidebar_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let tip = bindings::tip(if self.ws.layout.rail_collapsed { "Expand sidebar" } else { "Collapse sidebar" }, "toggleSidebar", cx);
        ui::icon_button("sidebar-btn", "icons/panel-left.svg", tip)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)))
            .into_any_element()
    }

    fn render_titlebar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.pane.panel;
        let name: AnyElement = match &self.rename {
            Some(Rename::Workspace(input)) => div().w(px(220.)).child(Input::new(input).small()).into_any_element(),
            _ => {
                let id = self.ws.id.clone();
                Button::new("ws-name")
                    .label(self.ws.name.clone())
                    .ghost()
                    .compact()
                    .dropdown_menu(move |mut menu, _, cx| {
                        menu = menu.menu("Rename workspace…", Box::new(RenameWorkspace)).separator();
                        let recent: Vec<_> = cx.global::<AppState>().store.recent().into_iter().filter(|w| w.id != id).take(8).collect();
                        let home = paths::home();
                        for w in recent {
                            let wid = w.id.clone();
                            let hint = paths::abbreviate(&w.folder, &home, 2);
                            menu =
                                menu.item(PopupMenuItem::new(format!("{}    {}", w.name, hint)).on_click(move |_, _, cx| app::open_workspace(&wid, None, cx)));
                        }
                        menu.separator().menu("Open folder…", Box::new(OpenFolder)).menu("New window", Box::new(NewWindow))
                    })
                    .into_any_element()
            }
        };
        let count = self.git_count.filter(|n| *n > 0);
        let bar = TitleBar::new()
            .h(px(TITLE_BAR))
            .bg(c(theme::RAIL))
            .border_b_1()
            .border_color(c(theme::LINE))
            .when(window.is_fullscreen(), |bar| bar.pl(px(FULL_SCREEN_TITLE_INSET)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .min_w_0()
                    .pl(px(4.))
                    // On top, the projects have no list on the left to collapse.
                    .when(!self.projects_on_top(cx), |d| d.child(self.sidebar_button(cx)))
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pr(px(10.))
                    .child(self.branch.clone())
                    .child(
                        ui::titlebar_button("text-btn", "icons/file-pen-line.svg", "Text", false)
                            .tooltip(ui::tooltip(bindings::tip("New text file, to paste into and read", "newTextFile", cx)))
                            .on_click(cx.listener(|this, _, window, cx| this.on_new_text_file(&NewTextFile, window, cx))),
                    )
                    .child(
                        ui::titlebar_button("files-btn", "icons/folder.svg", "Files", panel == Some(Panel::Files))
                            .tooltip(ui::tooltip(bindings::tip("Files", "toggleFiles", cx)))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Files, window, cx))),
                    )
                    .child(
                        ui::titlebar_button("git-btn", "icons/git-branch.svg", "Git", panel == Some(Panel::Git))
                            .when_some(count, |d, n| {
                                d.child(
                                    div()
                                        .min_w(px(18.))
                                        .h(px(17.))
                                        .px(px(5.))
                                        .rounded(px(9.))
                                        .bg(theme::ca(theme::AMBER, 0.15))
                                        .text_color(c(theme::AMBER))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(if n > 99 { "99+".to_string() } else { n.to_string() }),
                                )
                            })
                            .tooltip(ui::tooltip(match count {
                                Some(n) => bindings::tip(format!("Git status: {n} changed file{}", if n == 1 { "" } else { "s" }), "toggleGit", cx),
                                None => bindings::tip("Git status", "toggleGit", cx),
                            }))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Git, window, cx))),
                    )
                    .child(remote::button(self.remote.is_some(), cx).on_click(cx.listener(|this, _, window, cx| this.toggle_remote(window, cx)))),
            );
        // Files dropped from Finder on the title bar open in the editor.
        div()
            .flex_none()
            .w_full()
            .relative()
            .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| this.open_dropped(p.paths(), window, cx)))
            .child(bar)
            .children(ui::drop_light(cx))
            .into_any_element()
    }

    /// The settings button under the project list (or at the end of the bar on top), with a dot
    /// when a new version is waiting; then it opens Settings at Updates.
    fn settings_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let update = crate::update::needs_attention(cx);
        let tip = bindings::tip("Settings", "settings", cx);
        ui::icon_button("rail-settings", "icons/settings.svg", if update { format!("{tip}: a new version is available") } else { tip })
            .relative()
            .when(update, |d| d.child(div().absolute().top(px(3.)).right(px(3.)).size(px(7.)).rounded_full().bg(c(theme::AMBER))))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_settings_page(window, cx);
                if update {
                    this.show_settings_section(crate::settings_page::Section::Updates, cx);
                }
            }))
            .into_any_element()
    }

    fn new_project_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::icon_button("rail-new", "icons/plus.svg", bindings::tip("Add a folder as a project", "newProject", cx))
            .on_click(cx.listener(|this, _, window, cx| this.on_new_project(&NewProject, window, cx)))
            .into_any_element()
    }

    /// The list on the left collapsed: a square per project with its initials, in its colour, that
    /// shows it when clicked; the shown one is filled. Then new project and settings.
    fn render_rail_collapsed(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let entries = self.rail_entries(cx);
        self.rail_rows = entries.iter().map(|e| e.target.clone()).collect();
        let squares: Vec<AnyElement> = entries
            .into_iter()
            .enumerate()
            .map(|(n, e)| {
                let tint = e.color.unwrap_or_else(|| ui::name_color(&e.name));
                let tip = e.tally.add_to(format!("{}{}", e.name, nth_key("project", n, cx)));
                let target = e.target.clone();
                div()
                    .id(("rail-square", n))
                    .relative()
                    .w_full()
                    .flex()
                    .justify_center()
                    .py(px(3.))
                    .tooltip(ui::tooltip(tip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_target(&target, window, cx);
                    }))
                    // The shown project is marked at the edge, as its row is in the full list.
                    .when(e.active, |d| d.child(div().absolute().left_0().top(px(9.)).w(px(3.)).h(px(22.)).rounded_r(px(2.)).bg(c(tint))))
                    .child(
                        div()
                            .relative()
                            .size(px(34.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(e.active, |d| d.bg(c(tint)).text_color(c(theme::ON_AMBER)))
                            .when(!e.active, |d| {
                                d.bg(theme::ca(tint, 0.18))
                                    .border_1()
                                    .border_color(theme::ca(tint, 0.35))
                                    .text_color(c(tint))
                                    .hover(|s| s.bg(theme::ca(tint, 0.3)))
                            })
                            .child(ui::initials(&e.name))
                            // How many terminals (tabs) a project has, when it has more than one.
                            .when(e.count > 1, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(-4.))
                                        .right(px(-4.))
                                        .min_w(px(15.))
                                        .h(px(15.))
                                        .px(px(3.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(c(theme::RAIL))
                                        .bg(c(theme::RAISED))
                                        .text_size(px(9.5))
                                        .text_color(c(theme::TEXT))
                                        .child(e.count.min(99).to_string()),
                                )
                            }),
                    )
                    // Over the square's corner, on a patch of the list's own colour to stand out on any
                    // project's. Not in the square, whose border would be drawn across them.
                    .children(
                        ui::status_dots(e.tally.for_square())
                            .map(|dots| dots.absolute().top(px(-1.)).right(px(5.)).p(px(2.)).rounded_full().bg(c(theme::RAIL))),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .w(px(COLLAPSED_RAIL))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(c(theme::RAIL))
            .child(div().id("rail-list").track_scroll(&self.rail_scroll).flex_1().min_h_0().overflow_y_scroll().py(px(6.)).children(squares))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(c(theme::LINE))
                    .child(self.new_project_button(cx))
                    .child(self.settings_button(cx)),
            )
            .relative()
            .child(bindings::layer(Scope::Projects, |_, _| {}))
            .into_any_element()
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (targets, rows): (Vec<Target>, Vec<AnyElement>) = self.project_rows(false, cx).into_iter().unzip();
        self.rail_rows = targets;
        let end_mark = matches!(self.rail_drop, Some((Target::End, _)));
        let new_button = div()
            .id("new-project")
            .flex_1()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(9.))
            .rounded(px(7.))
            .border_1()
            .border_color(c(theme::LINE))
            .text_color(c(theme::MUTED))
            .hover(|s| s.border_color(c(theme::LINE_STRONG)).bg(c(theme::HOVER)).text_color(c(theme::TEXT)))
            .tooltip(ui::tooltip(bindings::tip("Add a folder as a project", "newProject", cx)))
            .on_click(cx.listener(|this, _, window, cx| this.on_new_project(&NewProject, window, cx)))
            .child(ui::icon("icons/plus.svg", 16.))
            .child("New project");
        div()
            .w(px(self.ws.layout.rail_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(c(theme::RAIL))
            .child(
                div()
                    .id("rail-list")
                    .track_scroll(&self.rail_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(6.))
                    .children(rows)
                    // Past the last row: a dragged project or section goes to the end of the list.
                    .when(end_mark, |d| d.child(div().h(px(2.)).mx(px(4.)).mt(px(2.)).rounded(px(1.)).bg(c(theme::AMBER))))
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<Dragged>, _, cx| this.drag_over(true, e, cx)))
                    .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| {
                        let at = this.rail_drop.take();
                        this.drop_dragged(dragged.clone(), at, cx);
                    })),
            )
            // A new version, offered next to the settings button.
            .children(crate::update::banner(cx).map(|card| card.mx(px(6.)).mb(px(6.))))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .p(px(8.))
                    .border_t_1()
                    .border_color(c(theme::LINE))
                    .child(new_button)
                    .child(self.settings_button(cx)),
            )
            .relative()
            .child(bindings::layer(Scope::Projects, |_, _| {}))
            .into_any_element()
    }

    /// The project list's rows: projects in order; a section's header comes where its first
    /// project is, its projects after it. `top` draws them for the bar along the top.
    fn project_rows(&mut self, top: bool, cx: &mut Context<Self>) -> Vec<(Target, AnyElement)> {
        let active = self.shown_project(cx);
        let projects = self.projects(cx);
        // Places in the list for ⌘1…⌘9 (a workspace is one), named in the bar's tooltips.
        let places: Vec<Target> = if top { self.rail_entries(cx).into_iter().map(|e| e.target).collect() } else { vec![] };
        let mut seen = HashSet::new();
        let mut rows: Vec<(Target, AnyElement)> = vec![];
        let project = |this: &Self, q: &Option<String>, in_section: bool, cx: &mut Context<Self>| {
            // A workspace's projects are not marked: the workspace is what is shown.
            let is_active = active.as_ref() == Some(q) && !(in_section && this.workspaces);
            let el = if top {
                let n = places.iter().position(|t| *t == Target::Project(q.clone())).unwrap_or(usize::MAX);
                this.project_chip(q, is_active, in_section, n, cx)
            } else {
                this.project_item(q, is_active, in_section, cx)
            };
            (Target::Project(q.clone()), el)
        };
        for p in &projects {
            match self.section_of(p).and_then(|s| self.ws.sections.iter().find(|x| x.id == s).cloned()) {
                Some(section) => {
                    if !seen.insert(section.id.clone()) {
                        continue;
                    }
                    let members: Vec<&Option<String>> = projects.iter().filter(|q| self.section_of(q).as_deref() == Some(&section.id)).collect();
                    let has_active = active.as_ref().is_some_and(|a| members.contains(&a));
                    let header = if top {
                        self.section_chip(&section, members.len(), has_active, cx)
                    } else {
                        self.section_header(&section, members.len(), has_active, cx)
                    };
                    rows.push((Target::Section(section.id.clone()), header));
                    if !section.collapsed {
                        for q in members {
                            rows.push(project(self, q, true, cx));
                        }
                    }
                }
                None => rows.push(project(self, p, false, cx)),
            }
        }
        rows
    }

    /// The chevron before a section's name. On a workspace it is a button of its own that shows or
    /// hides the projects, as a click on the name shows the workspace.
    fn section_chevron(&self, section: &Section, cx: &mut Context<Self>) -> Stateful<Div> {
        let sid = section.id.clone();
        let collapsed = section.collapsed;
        div()
            .id(SharedString::from(format!("section-fold-{sid}")))
            .flex_none()
            .rounded(px(4.))
            .text_color(c(theme::FAINT))
            .child(ui::icon(if collapsed { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" }, 12.))
            .when(self.workspaces, |d| {
                d.hover(|s| s.bg(c(theme::LINE_STRONG)).text_color(c(theme::TEXT)))
                    .tooltip(ui::tooltip(if collapsed { "Show its projects" } else { "Hide its projects" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_section(&sid, cx);
                    }))
            })
    }

    /// A section's heading in the list on the left. A click shows or hides its projects; with
    /// sections open as workspaces it shows the workspace, and its chevron shows or hides them.
    fn section_header(&self, section: &Section, count: usize, has_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let sid = section.id.clone();
        let workspace = self.workspaces;
        let renaming = matches!(&self.rename, Some(Rename::Section(rid, _)) if *rid == sid);
        let name: AnyElement = match &self.rename {
            Some(Rename::Section(rid, input)) if *rid == sid => Input::new(input).small().into_any_element(),
            _ => div().truncate().child(section.name.clone()).into_any_element(),
        };
        let (click_sid, menu_sid, more_sid, label) = (sid.clone(), sid.clone(), sid.clone(), section.name.clone());
        let more_weak = weak.clone();
        // A shown workspace is marked as a shown project is; a hidden section holding the active
        // project shows where you are.
        let marked = has_active && (workspace || section.collapsed);
        let tip = match (workspace, section.collapsed) {
            (true, _) => "Show this workspace",
            (false, true) => "Show this section's projects",
            (false, false) => "Hide this section's projects",
        };
        let header = div()
            .id(SharedString::from(format!("section-{sid}")))
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(if workspace { 32. } else { 26. }))
            .mt(px(6.))
            .mb(px(2.))
            .pl(px(6.))
            .pr(px(32.))
            .rounded(px(6.))
            .when(!workspace, |d| {
                d.text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(theme::MUTED))
                    .hover(|s| s.bg(c(theme::HOVER)).text_color(c(theme::TEXT_SOFT)))
            })
            .when(workspace, |d| d.font_weight(FontWeight::MEDIUM).text_color(c(theme::TEXT_SOFT)).hover(|s| s.bg(c(theme::HOVER))))
            .when(marked, |d| {
                d.bg(c(theme::RAISED))
                    .text_color(c(theme::TEXT))
                    .child(div().absolute().left_0().top(px(6.)).bottom(px(6.)).w(px(3.)).rounded(px(2.)).bg(c(theme::AMBER)))
            })
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_section(&click_sid, window, cx);
                } else if this.workspaces {
                    this.select_workspace(&click_sid, window, cx);
                } else {
                    this.toggle_section(&click_sid, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Section(sid.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(self.section_chevron(section, cx))
            .when(workspace, |d| d.child(ui::icon("icons/layers.svg", 14.).flex_none().text_color(if marked { c(theme::AMBER) } else { c(theme::MUTED) })))
            .child(div().flex_1().min_w_0().child(name))
            .children(self.folded_dots(section, cx))
            .child(div().flex_none().font_weight(FontWeight::NORMAL).text_color(c(theme::FAINT)).child(count.to_string()));
        drop_mark(header, mark(&self.rail_drop, &Target::Section(sid.clone())), false)
            .child(
                div().absolute().top(px(2.)).right(px(5.)).child(
                    Button::new(SharedString::from(format!("section-more-{sid}")))
                        .icon(IconName::Ellipsis)
                        .ghost()
                        .xsmall()
                        .tooltip("More")
                        .dropdown_menu(move |m, w, cx| section_menu(more_weak.clone(), more_sid.clone(), m, w, cx)),
                ),
            )
            .context_menu(move |m, w, cx| section_menu(weak.clone(), menu_sid.clone(), m, w, cx))
            .into_any_element()
    }

    /// The folder and branch a project's row shows: those of the terminal it shows, or with none the
    /// folder it keeps.
    fn project_place(&self, project: &Option<String>, cx: &App) -> Option<(PathBuf, Option<String>)> {
        match self.project_tab(project, cx) {
            Some(i) => {
                let info = &self.terminals[i].read(cx).info;
                Some((info.cwd.clone(), info.branch.clone()))
            }
            None => self.group_folder(project).map(|folder| (folder, None)),
        }
    }

    /// A project in the list on the left: its name, how many terminals it has, and the folder,
    /// branch and running programs of the terminal it shows. One with no terminal shows its name and
    /// folder. Under a section it is indented.
    fn project_item(&self, project: &Option<String>, active: bool, in_section: bool, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let list = cx.global::<Settings>().file.terminal_list.clone();
        let members = self.project_members(project, cx);
        let tally = self.tally(&members, cx);
        let Some((cwd, branch)) = self.project_place(project, cx) else { return div().into_any_element() };
        let group = project.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g)).cloned();
        let key = project.clone().unwrap_or_else(|| "none".into());
        let renaming = matches!((&self.rename, &group), (Some(Rename::Group(rid, _)), Some(g)) if *rid == g.id);
        let label = self.project_name(project, cx);
        let name: AnyElement = match (&self.rename, &group) {
            (Some(Rename::Group(rid, input)), Some(g)) if *rid == g.id => Input::new(input).small().into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { c(theme::TEXT) } else { c(theme::TEXT_SOFT) })
                .child(self.project_name(project, cx))
                .into_any_element(),
        };
        let folder = list.show_folder.then(|| paths::abbreviate(&cwd, &home, 2));
        let branch = branch.filter(|_| list.show_branch);
        let running: Vec<String> =
            if list.show_program { members.iter().filter_map(|&i| self.terminals[i].read(cx).info.process.clone()).collect() } else { vec![] };
        let compact = folder.is_none() && branch.is_none() && running.is_empty();
        let meta = (branch.is_some() || !running.is_empty()).then(|| {
            div()
                .flex()
                .gap(px(10.))
                .mt(px(3.))
                .text_size(px(11.5))
                .text_color(c(theme::FAINT))
                .min_w_0()
                .when_some(branch, |d, b| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .child(ui::icon("icons/git-branch.svg", 12.).text_color(c(theme::FAINT)))
                            .child(div().truncate().child(b)),
                    )
                })
                .when(!running.is_empty(), |d| d.child(div().flex_none().truncate().text_color(self.project_hue(project)).child(running.join(", "))))
        });
        let (top, bar) = if compact { (5., 7.) } else { (7., 9.) };
        let click_project = project.clone();
        let click_gid = group.as_ref().map(|g| g.id.clone());
        let item = div()
            .id(SharedString::from(format!("project-{key}")))
            .relative()
            .px(px(13.))
            .py(px(if compact { 6. } else { 8. }))
            .pr(px(36.))
            .mb(px(2.))
            .rounded(px(7.))
            .when(in_section, |d| {
                d.ml(px(12.)).child(div().absolute().left(px(-7.)).top(px(2.)).bottom(px(2.)).w(px(2.)).rounded(px(1.)).bg(c(theme::LINE_STRONG)))
            })
            .when(active, |d| {
                d.bg(c(theme::RAISED)).child(div().absolute().left_0().top(px(bar)).bottom(px(bar)).w(px(3.)).rounded(px(2.)).bg(c(theme::AMBER)))
            })
            .when(!active, |d| d.hover(|s| s.bg(c(theme::HOVER))))
            .when(!renaming, |d| d.on_drag(Dragged::Project(project.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .tooltip(ui::tooltip(tally.add_to(paths::tildify(&cwd, &home))))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| match &click_gid {
                Some(gid) if e.click_count() >= 2 => this.start_rename_group(gid, window, cx),
                _ => this.select_project(click_project.clone(), window, cx),
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(swatch(group.as_ref().and_then(|g| g.color.as_deref())))
                    .child(name)
                    .children(ui::status_dots(tally))
                    .when(!members.is_empty(), |d| d.child(div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(members.len().to_string()))),
            )
            .children(folder.map(|f| div().mt(px(1.)).pl(px(18.)).truncate().text_size(px(12.)).text_color(c(theme::MUTED)).child(f)))
            .children(meta.map(|m| m.pl(px(18.))));
        let item = drop_mark(item, mark(&self.rail_drop, &Target::Project(project.clone())), false);
        let weak = cx.entity().downgrade();
        let (more_weak, more_project) = (weak.clone(), project.clone());
        let menu_project = project.clone();
        item.child(
            div().absolute().top(px(top - 1.)).right(px(5.)).child(
                Button::new(SharedString::from(format!("project-more-{key}")))
                    .icon(IconName::Ellipsis)
                    .ghost()
                    .xsmall()
                    .tooltip("More")
                    .dropdown_menu(move |m, w, cx| project_menu(more_weak.clone(), more_project.clone(), m, w, cx)),
            ),
        )
        .context_menu(move |m, w, cx| project_menu(weak.clone(), menu_project.clone(), m, w, cx))
        .into_any_element()
    }

    /// The projects along the top, when the settings put them there: one item per project in the
    /// list's order (a section's name comes first and folds its projects away), then new project
    /// and settings. It holds what the list on the left holds and drags the same way, across.
    fn render_project_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (targets, items): (Vec<Target>, Vec<AnyElement>) = self.project_rows(true, cx).into_iter().unzip();
        self.rail_rows = targets;
        let end_mark = matches!(self.rail_drop, Some((Target::End, _)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(40.))
            .pl(px(6.))
            .pr(px(8.))
            .bg(c(theme::RAIL))
            .border_b_1()
            .border_color(c(theme::LINE))
            .child(
                div()
                    .id("rail-list")
                    .track_scroll(&self.rail_scroll)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    // Room for the mark before the first project while one is dragged.
                    .px(px(3.))
                    .overflow_x_scroll()
                    .children(items)
                    // Past the last project: a dragged project, section or tab goes to the end.
                    .when(end_mark, |d| d.child(div().flex_none().w(px(2.)).h(px(20.)).rounded(px(1.)).bg(c(theme::AMBER))))
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<Dragged>, _, cx| this.drag_over(true, e, cx)))
                    .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| {
                        let at = this.rail_drop.take();
                        this.drop_dragged(dragged.clone(), at, cx);
                    })),
            )
            .child(self.new_project_button(cx))
            .child(self.settings_button(cx))
            .relative()
            .child(bindings::layer(Scope::Projects, |_, _| {}))
            .into_any_element()
    }

    /// A project in the bar along the top: its colour, name, how many terminals it has and what
    /// runs in them; its folder and branch are in its tooltip. `n` is its place in the list (⌘1…⌘9).
    fn project_chip(&self, project: &Option<String>, active: bool, in_section: bool, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let show_program = cx.global::<Settings>().file.terminal_list.show_program;
        let members = self.project_members(project, cx);
        let tally = self.tally(&members, cx);
        let Some((cwd, branch)) = self.project_place(project, cx) else { return div().into_any_element() };
        let group = project.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g)).cloned();
        let key = project.clone().unwrap_or_else(|| "none".into());
        let renaming = matches!((&self.rename, &group), (Some(Rename::Group(rid, _)), Some(g)) if *rid == g.id);
        let label = self.project_name(project, cx);
        let name: AnyElement = match (&self.rename, &group) {
            (Some(Rename::Group(rid, input)), Some(g)) if *rid == g.id => div().w(px(140.)).child(Input::new(input).xsmall()).into_any_element(),
            _ => div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { c(theme::TEXT) } else { c(theme::TEXT_SOFT) })
                .child(label.clone())
                .into_any_element(),
        };
        let running: Vec<String> =
            if show_program { members.iter().filter_map(|&i| self.terminals[i].read(cx).info.process.clone()).collect() } else { vec![] };
        let tip = tally.add_to(format!(
            "{}{}{}",
            paths::tildify(&cwd, &home),
            branch.as_ref().map(|b| format!(" on {b}")).unwrap_or_default(),
            nth_key("project", n, cx)
        ));
        let (click_project, click_gid) = (project.clone(), group.as_ref().map(|g| g.id.clone()));
        let chip = div()
            .id(SharedString::from(format!("project-{key}")))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .h(px(28.))
            .max_w(px(260.))
            .pl(px(10.))
            .pr(px(3.))
            .rounded(px(7.))
            .when(active, |d| {
                d.bg(c(theme::RAISED)).child(div().absolute().left(px(10.)).right(px(10.)).bottom_0().h(px(2.)).rounded(px(1.)).bg(c(theme::AMBER)))
            })
            .when(!active, |d| d.hover(|s| s.bg(c(theme::HOVER))))
            // A project filed under a section sits on a line that runs on from the section's name.
            .when(in_section, |d| d.child(div().absolute().left(px(-2.)).right(px(-2.)).bottom(px(-5.)).h(px(2.)).bg(c(theme::LINE_STRONG))))
            .when(!renaming, |d| d.on_drag(Dragged::Project(project.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| match &click_gid {
                Some(gid) if e.click_count() >= 2 => this.start_rename_group(gid, window, cx),
                _ => this.select_project(click_project.clone(), window, cx),
            }))
            .child(swatch(group.as_ref().and_then(|g| g.color.as_deref())))
            .child(name)
            .children(ui::status_dots(tally))
            .when(!members.is_empty(), |d| d.child(div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(members.len().to_string())))
            .when(!running.is_empty(), |d| {
                d.child(div().flex_none().max_w(px(96.)).truncate().text_size(px(11.5)).text_color(self.project_hue(project)).child(running.join(", ")))
            });
        let weak = cx.entity().downgrade();
        let (more_weak, more_project, menu_project) = (weak.clone(), project.clone(), project.clone());
        drop_mark(chip, mark(&self.rail_drop, &Target::Project(project.clone())), true)
            .child(
                Button::new(SharedString::from(format!("project-more-{key}")))
                    .icon(IconName::Ellipsis)
                    .ghost()
                    .xsmall()
                    .tooltip("More")
                    .dropdown_menu(move |m, w, cx| project_menu(more_weak.clone(), more_project.clone(), m, w, cx)),
            )
            .context_menu(move |m, w, cx| project_menu(weak.clone(), menu_project.clone(), m, w, cx))
            .into_any_element()
    }

    /// A section in the bar along the top: its name and how many projects it holds, before them.
    /// A click shows or hides its projects; with sections open as workspaces it shows the workspace,
    /// and its chevron shows or hides them.
    fn section_chip(&self, section: &Section, count: usize, has_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let sid = section.id.clone();
        let workspace = self.workspaces;
        let marked = has_active && (workspace || section.collapsed);
        let renaming = matches!(&self.rename, Some(Rename::Section(rid, _)) if *rid == sid);
        let name: AnyElement = match &self.rename {
            Some(Rename::Section(rid, input)) if *rid == sid => div().w(px(120.)).child(Input::new(input).xsmall()).into_any_element(),
            _ => div().truncate().child(section.name.clone()).into_any_element(),
        };
        let (click_sid, menu_sid, label) = (sid.clone(), sid.clone(), section.name.clone());
        let chip = div()
            .id(SharedString::from(format!("section-{sid}")))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(28.))
            .max_w(px(200.))
            .px(px(7.))
            .rounded(px(6.))
            .when(!workspace, |d| {
                d.text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(theme::MUTED))
                    .hover(|s| s.bg(c(theme::HOVER)).text_color(c(theme::TEXT_SOFT)))
            })
            .when(workspace, |d| d.font_weight(FontWeight::MEDIUM).text_color(c(theme::TEXT_SOFT)).hover(|s| s.bg(c(theme::HOVER))))
            // A shown workspace is marked as a shown project is; a hidden section holding the
            // active project shows where you are.
            .when(marked, |d| {
                d.bg(c(theme::RAISED))
                    .text_color(c(theme::TEXT))
                    .child(div().absolute().left(px(8.)).right(px(8.)).bottom_0().h(px(2.)).rounded(px(1.)).bg(c(theme::AMBER)))
            })
            // The line its projects sit on starts here.
            .when(!section.collapsed, |d| d.child(div().absolute().left(px(4.)).right(px(-2.)).bottom(px(-5.)).h(px(2.)).bg(c(theme::LINE_STRONG))))
            .tooltip(ui::tooltip(match (workspace, section.collapsed) {
                (true, _) => "Show this workspace",
                (false, true) => "Show this section's projects",
                (false, false) => "Hide this section's projects",
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_section(&click_sid, window, cx);
                } else if this.workspaces {
                    this.select_workspace(&click_sid, window, cx);
                } else {
                    this.toggle_section(&click_sid, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Section(sid.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(self.section_chevron(section, cx))
            .when(workspace, |d| d.child(ui::icon("icons/layers.svg", 13.).flex_none().text_color(if marked { c(theme::AMBER) } else { c(theme::MUTED) })))
            .child(div().min_w_0().child(name))
            .children(self.folded_dots(section, cx))
            .child(div().flex_none().font_weight(FontWeight::NORMAL).text_color(c(theme::FAINT)).child(count.to_string()));
        drop_mark(chip, mark(&self.rail_drop, &Target::Section(sid)), true)
            .context_menu(move |m, w, cx| section_menu(weak.clone(), menu_sid.clone(), m, w, cx))
            .into_any_element()
    }

    /// The row above the terminal: the active project's (or workspace's) terminals as tabs, and a
    /// button for another one.
    fn render_tab_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let members = self.shown_members(cx);
        let workspace = self.shown_workspace(cx);
        let ask = workspace.is_some() && cx.global::<Settings>().file.terminal_list.workspace_new_terminal == NewTerminalIn::Ask;
        let new_button: AnyElement = if ask {
            // A menu of the workspace's projects: the new terminal goes in the one picked.
            let weak = cx.entity().downgrade();
            let sid = workspace.unwrap_or_default();
            let choices: Vec<(Option<String>, String)> = self
                .projects(cx)
                .into_iter()
                .filter(|p| self.section_of(p).as_deref() == Some(sid.as_str()))
                .map(|p| {
                    let name = self.project_name(&p, cx);
                    (p, name)
                })
                .collect();
            Button::new("tab-new")
                .icon(Icon::default().path("icons/plus.svg"))
                .ghost()
                .small()
                .tooltip("New terminal in…")
                .dropdown_menu(move |mut menu, _, _| {
                    for (p, name) in &choices {
                        let p = p.clone();
                        menu = menu.item(PopupMenuItem::new(name.clone()).on_click(on_ws(&weak, move |v, _, cx| v.new_terminal_in_project(p.clone(), cx))));
                    }
                    menu
                })
                .into_any_element()
        } else {
            ui::icon_button("tab-new", "icons/plus.svg", bindings::tip("New terminal in the same folder", "newTerminal", cx))
                .on_click(cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx)))
                .into_any_element()
        };
        self.tab_rows = members.iter().map(|&ix| Target::Term(self.terminals[ix].read(cx).state.id.clone())).collect();
        let tabs: Vec<AnyElement> = members.iter().enumerate().map(|(n, &ix)| self.tab_item(ix, n, cx)).collect();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(38.))
            .px(px(3.))
            .bg(c(theme::RAIL))
            .border_b_1()
            .border_color(c(theme::LINE))
            .relative()
            .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| this.open_dropped(p.paths(), window, cx)))
            .child(
                div()
                    .id("tab-strip")
                    .track_scroll(&self.tab_scroll)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    // Room for the mark before the first tab or after the last while one is dragged.
                    .px(px(3.))
                    .min_w_0()
                    .overflow_x_scroll()
                    .children(tabs)
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<Dragged>, _, cx| this.drag_over(false, e, cx)))
                    .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| {
                        let at = this.tab_drop.take();
                        this.drop_dragged(dragged.clone(), at, cx);
                    })),
            )
            .child(new_button)
            .children(ui::drop_light(cx))
            .child(bindings::layer(Scope::TerminalTabs, |_, _| {}))
            .into_any_element()
    }

    /// What the screen says when no terminal is on it.
    fn empty_text(&self, cx: &App) -> Option<String> {
        if self.active.is_some() {
            return None;
        }
        let name = match self.shown_workspace(cx) {
            Some(sid) => self.section_name(&sid),
            None => self.shown_project(cx).map(|p| self.project_name(&p, cx)),
        };
        Some(name.map_or_else(|| "No terminals open.".to_string(), |name| format!("No terminal open in {name}.")))
    }

    /// The screen of a project with no terminal: Tern's mark, which project it is and a way to open
    /// one.
    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let keys = bindings::shortcut("newTerminal", cx).map(|keys| div().text_size(px(11.5)).text_color(c(theme::FAINT)).child(keys));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(ui::wordmark(30., cx).text_color(c(theme::FAINT)))
            .child(div().mt(px(14.)).mb(px(18.)).max_w_full().truncate().text_color(c(theme::MUTED)).children(self.empty_text(cx)))
            .child(
                ui::text_button("empty-new", "New terminal")
                    .children(keys)
                    .on_click(cx.listener(|this, _, window, cx| this.on_new_terminal(&NewTerminal, window, cx))),
            )
            .into_any_element()
    }

    /// One terminal's tab: `n` is its place in the project (⌘1…⌘9).
    fn tab_item(&self, ix: usize, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let weak = cx.entity().downgrade();
        let list = cx.global::<Settings>().file.terminal_list.clone();
        let t = self.terminals[ix].read(cx);
        let id = t.state.id.clone();
        let active = self.active == Some(ix);
        let name: AnyElement = match &self.rename {
            Some(Rename::Terminal(rid, input)) if *rid == t.state.id => div().w(px(140.)).child(Input::new(input).xsmall()).into_any_element(),
            _ => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { c(theme::TEXT) } else { c(theme::MUTED) })
                .child(t.tab_name())
                .into_any_element(),
        };
        let process = t.info.process.clone().filter(|_| list.show_program);
        // In a workspace a tab carries its project's colour, and its tooltip the project's name.
        let project = matches!(self.owner_of(&t.state.group), Owner::Workspace(_)).then(|| {
            let group = t.state.group.as_ref().and_then(|g| self.ws.groups.iter().find(|x| &x.id == g));
            (group.and_then(|g| g.color.clone()), group.map(|g| g.name.clone()).unwrap_or_default())
        });
        let tip = format!(
            "{}{}{}",
            project.as_ref().map(|(_, name)| format!("{name}: ")).unwrap_or_default(),
            paths::tildify(&t.info.cwd, &home),
            nth_key("tab", n, cx)
        );
        let tip = t.status.label().map(|said| format!("{tip}  ·  {said}")).unwrap_or(tip);
        // A coloured terminal's tab is tinted, as its row is in the list.
        let tint = t.state.color.as_deref().and_then(theme::tab_color);
        let k = list.color_strength;
        let (bg_idle, bg_hover, bg_active) = match tint {
            Some(tk) => (Some(theme::ca(tk, k)), theme::ca(tk, (k * 1.45).min(1.)), theme::ca(tk, (k * 2.).min(1.))),
            None => (None, c(theme::HOVER), c(theme::RAISED)),
        };
        let menu_id = id.clone();
        let renaming = matches!(&self.rename, Some(Rename::Terminal(rid, _)) if *rid == id);
        let label = t.tab_name();
        let tab = div()
            .id(SharedString::from(format!("tab-{id}")))
            .group("tab-item")
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .min_w(px(96.))
            .max_w(px(220.))
            .pl(px(11.))
            .pr(px(5.))
            .rounded(px(7.))
            .when_some(bg_idle.filter(|_| !active), |d, bg| d.bg(bg))
            .when(active, |d| d.bg(bg_active).child(div().absolute().left(px(10.)).right(px(10.)).bottom_0().h(px(2.)).rounded(px(1.)).bg(c(theme::AMBER))))
            .when(!active, |d| d.hover(move |s| s.bg(bg_hover)))
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_terminal(ix, window, cx);
                } else {
                    this.activate(ix, window, cx);
                }
            }))
            .capture_any_mouse_down(cx.listener(move |this, e, window, cx| {
                if bindings::closes_tab(e, Scope::TerminalTabs, cx) {
                    cx.stop_propagation();
                    this.close_terminal(ix, window, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Term(id.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .children(project.map(|(color, _)| swatch(color.as_deref())))
            .child(name)
            .children(ui::status_dots(self.tally(&[ix], cx)))
            .children(process.map(|p| div().flex_none().text_size(px(11.5)).text_color(c(theme::AMBER)).child(p)));
        drop_mark(tab, mark(&self.tab_drop, &Target::Term(id.clone())), true)
            .child(
                div()
                    .id(SharedString::from(format!("tab-close-{id}")))
                    .size(px(18.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .when(!active, |d| d.invisible().group_hover("tab-item", |s| s.visible()))
                    .hover(|s| s.bg(c(theme::LINE_STRONG)))
                    .tooltip(ui::tooltip(bindings::tip("Close terminal", "closeTab", cx)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_terminal(ix, window, cx);
                    }))
                    .child(ui::icon("icons/close.svg", 13.)),
            )
            .context_menu(move |m, w, cx| terminal_menu(weak.clone(), menu_id.clone(), m, w, cx))
            .into_any_element()
    }

    fn start_drag(&mut self, kind: &'static str, e: &MouseDownEvent, window: &Window, cx: &App) {
        let x = f32::from(e.position.x);
        let rail = self.rail_width(cx);
        let l = &self.ws.layout;
        self.drag = Some(match kind {
            "rail" => Drag::Rail { x0: x, w0: l.rail_width },
            "panel" => Drag::Panel { x0: x, w0: l.panel_width },
            _ => {
                let used = rail + if l.panel.is_some() { l.panel_width + 5. } else { 0. } + 10.;
                Drag::Editor { x0: x, f0: l.editor_fraction, total: (f32::from(window.viewport_size().width) - used).max(300.) }
            }
        });
    }

    fn drag_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.save(cx);
            return;
        }
        let x = f32::from(e.position.x);
        let l = &mut self.ws.layout;
        match drag {
            Drag::Rail { x0, w0 } => l.rail_width = (w0 + x - x0).clamp(150., 420.),
            Drag::Panel { x0, w0 } => l.panel_width = (w0 + x - x0).clamp(180., 640.),
            Drag::Editor { x0, f0, total } => l.editor_fraction = (f0 - (x - x0) / total).clamp(0.15, 0.85),
        }
        cx.notify();
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before anything is drawn: this window's accent is its project's colour.
        theme::set_accent(self.accent(cx));
        if !cx.has_active_drag() {
            // A drag let go outside the list or the tab bar leaves no mark behind.
            self.rail_drop = None;
            self.tab_drop = None;
        }
        let layout = self.ws.layout.clone();
        let panel = self.pane.panel;
        let terminal: AnyElement = match self.active.and_then(|i| self.terminals.get(i)) {
            Some(t) => t.clone().into_any_element(),
            None => self.render_empty(cx),
        };
        let terminal = div().size_full().flex().flex_col().child(self.render_tab_bar(cx)).child(div().flex_1().min_h_0().child(terminal)).into_any_element();
        let editor = self.pane.editor.clone();
        let has_editor = !editor.read(cx).is_empty();
        let titlebar = self.render_titlebar(window, cx);
        // The projects: a list on the left (perhaps collapsed to squares) or a bar along the top.
        let top = self.projects_on_top(cx);
        let collapsed = self.ws.layout.rail_collapsed;
        let (rail, project_bar) = match (top, collapsed) {
            (true, _) => (None, Some(self.render_project_bar(cx))),
            (false, true) => (Some(self.render_rail_collapsed(cx)), None),
            (false, false) => (Some(self.render_rail(cx)), None),
        };
        // In the corner, one above the other.
        let (update, notice, voice) = (self.render_update(cx), self.render_notice(cx), self.render_voice(cx));
        let corner = (update.is_some() || notice.is_some() || voice.is_some()).then(|| {
            div().absolute().bottom(px(16.)).right(px(16.)).flex().flex_col().items_end().gap(px(10.)).children(update).children(voice).children(notice)
        });
        // Under the title bar, and cut off at the window's edge while it slides in.
        let remote = self.remote.as_ref().map(|(panel, _)| div().absolute().top(px(TITLE_BAR)).bottom_0().right_0().child(panel.clone()));
        let page = self.settings_page.clone().filter(|_| self.settings_open);
        // A mouse button pressed for a new binding doesn't run the one it has.
        let choosing = page.as_ref().is_some_and(|p| p.read(cx).is_choosing(cx));
        let palette = self.palette.as_ref().map(|p| {
            div()
                .id("palette-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .pt(px(64.))
                .bg(hsla(0., 0., 0., 0.3))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_palette(window, cx)))
                .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(p.view.clone()))
        });
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(c(theme::BG))
            .text_color(c(theme::TEXT))
            .text_size(px(13.))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_new_terminal_in_folder))
            .on_action(cx.listener(Self::on_new_project))
            .on_action(cx.listener(Self::on_new_text_file))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_close_window))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::focus_terminal))
            .on_action(cx.listener(|this, _: &ToggleFiles, window, cx| this.toggle_panel(Panel::Files, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleGit, window, cx| this.toggle_panel(Panel::Git, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleRemote, window, cx| this.toggle_remote(window, cx)))
            .on_action(cx.listener(|this, _: &NextTerminal, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTerminal, window, cx| this.cycle(-1, window, cx)))
            .on_action(cx.listener(|this, _: &NextProject, window, cx| this.cycle_project(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevProject, window, cx| this.cycle_project(-1, window, cx)))
            .on_action(|a: &RunCommand, window, cx| bindings::run(&a.id, window, cx))
            .on_action(cx.listener(|this, a: &SelectTerminal, window, cx| this.select_nth(a.index, window, cx)))
            .on_action(cx.listener(|this, a: &SelectProject, window, cx| this.select_project_nth(a.index, window, cx)))
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| this.open_palette(PaletteMode::Commands, window, cx)))
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| this.open_palette(PaletteMode::Open, window, cx)))
            .on_action(cx.listener(|this, _: &FormatDocument, window, cx| this.format_document(window, cx)))
            .on_action(cx.listener(|this, _: &GoToDefinition, window, cx| this.pane.editor.update(cx, |ed, cx| ed.go_to_definition(window, cx))))
            .on_action(cx.listener(|this, _: &ToggleRendered, window, cx| this.pane.editor.update(cx, |ed, cx| ed.toggle_rendered(window, cx))))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)))
            .on_action(cx.listener(|this, _: &ReadAloud, window, cx| {
                this.read_aloud(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ReadLastResponse, _, cx| {
                this.read_last_response(cx);
            }))
            .on_action(cx.listener(|this, _: &PauseReading, _, cx| this.pause_reading(cx)))
            .on_action(cx.listener(|this, _: &Dictate, window, cx| this.dictate(window, cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| {
                if let Some(t) = this.active.and_then(|i| this.terminals.get(i)).cloned() {
                    t.update(cx, |t, cx| t.clear(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FontBigger, _, cx| {
                let s = cx.global::<Settings>().font_size + 1.;
                this.set_font_size(s, cx)
            }))
            .on_action(cx.listener(|this, _: &FontSmaller, _, cx| {
                let s = cx.global::<Settings>().font_size - 1.;
                this.set_font_size(s, cx)
            }))
            .on_action(cx.listener(|this, _: &FontReset, _, cx| {
                let s = cx.global::<Settings>().file.font_size;
                this.set_font_size(s, cx)
            }))
            .on_action(cx.listener(|this, _: &RenameWorkspace, window, cx| this.start_rename_workspace(window, cx)))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            // Here rather than in the terminal, which hears of keys only while it has focus: a ⌘-clicked file
            // opens in the editor and takes it, with ⌘ still down.
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| this.hover_links(e.modifiers.platform, window, cx)))
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_drag_move(|e: &DragMoveEvent<ExternalPaths>, window, cx| ui::notice_pointer(&e.event, window, cx))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        this.save(cx);
                    }
                }),
            )
            .child(titlebar)
            .when_some(page, |d, page| d.child(div().flex_1().min_h_0().child(page)))
            .when(!self.settings_open, |d| {
                d.children(project_bar).child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .children(rail)
                        // The collapsed list has one width; only the full list can be resized.
                        .when(!top && !collapsed, |d| {
                            d.child(
                                ui::splitter("split-rail")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| this.start_drag("rail", e, window, cx))),
                            )
                        })
                        .when(!top && collapsed, |d| d.child(div().w(px(1.)).h_full().flex_none().bg(c(theme::LINE))))
                        .when(panel.is_some(), |d| {
                            d.child(div().w(px(layout.panel_width)).h_full().flex_none().bg(c(theme::RAIL)).child(match panel {
                                Some(Panel::Git) => self.pane.git.clone().into_any_element(),
                                _ => self.pane.explorer.clone().into_any_element(),
                            }))
                            .child(
                                ui::splitter("split-panel")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| this.start_drag("panel", e, window, cx))),
                            )
                        })
                        .child(div().flex().flex_1().min_w_0().h_full().child(div().flex_1().min_w(px(200.)).h_full().child(terminal)).when(has_editor, |d| {
                            d.child(
                                ui::splitter("split-editor")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| this.start_drag("editor", e, window, cx))),
                            )
                            .child(
                                div()
                                    .w(relative(layout.editor_fraction))
                                    .min_w(px(240.))
                                    .h_full()
                                    .flex_none()
                                    .relative()
                                    .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| this.open_dropped(p.paths(), window, cx)))
                                    .child(editor)
                                    .children(ui::drop_light(cx)),
                            )
                        })),
                )
            })
            .when(!choosing, |d| d.child(bindings::layer(Scope::Anywhere, |_, _| {})))
            .children(remote)
            .children(corner)
            .children(palette)
    }
}

/// The key for the nth project or tab, after its name in a tooltip.
fn nth_key(kind: &str, n: usize, cx: &App) -> String {
    bindings::shortcut(&format!("{kind}{}", n + 1), cx).map(|keys| format!("  ({keys})")).unwrap_or_default()
}

// ---------- menus for terminals and groups ----------

/// A menu click that runs `f` on the workspace.
fn on_ws(
    ws: &WeakEntity<WorkspaceView>,
    f: impl Fn(&mut WorkspaceView, &mut Window, &mut Context<WorkspaceView>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let ws = ws.clone();
    move |_, window, cx| {
        let _ = ws.update(cx, |v, cx| f(v, window, cx));
    }
}

/// Where `at` puts a dragged item if `target` is what it is over.
fn mark(at: &DropAt, target: &Target) -> Option<Side> {
    at.as_ref().filter(|(t, _)| t == target).map(|(_, side)| *side)
}

/// Shows where a dragged item would go: a line just before or after a row (or, `across`, a tab),
/// or a tint over it for "into".
fn drop_mark<E: ParentElement + Styled>(el: E, side: Option<Side>, across: bool) -> E {
    let line = || {
        let d = div().absolute().rounded(px(1.)).bg(c(theme::AMBER));
        if across { d.top(px(4.)).bottom(px(4.)).w(px(2.)) } else { d.left(px(4.)).right(px(4.)).h(px(2.)) }
    };
    match side {
        Some(Side::Before) => el.child(if across { line().left(px(-3.)) } else { line().top(px(-2.)) }),
        Some(Side::After) => el.child(if across { line().right(px(-3.)) } else { line().bottom(px(-2.)) }),
        Some(Side::Into) => el.bg(theme::ca(theme::AMBER, 0.16)),
        None => el,
    }
}

fn swatch(name: Option<&str>) -> Div {
    let d = div().size(px(10.)).flex_none().rounded_full();
    match name.and_then(theme::tab_color) {
        Some(tk) => d.bg(c(tk)),
        None => d.border_1().border_color(c(theme::FAINT)),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|f| f.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// What a colour menu does with the colour picked (None for no colour).
type PickColor = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// "None" and each colour, with a swatch; the current one is checked.
fn color_items(mut menu: PopupMenu, current: Option<String>, pick: PickColor) -> PopupMenu {
    for name in std::iter::once(None).chain(TAB_COLORS.iter().map(|c| Some(c.to_string()))) {
        let label = name.as_deref().map(capitalize).unwrap_or_else(|| "None".into());
        let shown = name.clone();
        let chosen = name.clone();
        let pick = pick.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| div().flex().items_center().gap(px(8.)).child(swatch(shown.as_deref())).child(label.clone()))
                .checked(current == name)
                .on_click(move |_, window, cx| pick(chosen.clone(), window, cx)),
        );
    }
    menu
}

/// A tab's menu: rename, copy its path, colour it, and move it to another project.
fn terminal_menu(ws: WeakEntity<WorkspaceView>, id: String, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    let (color, group, groups, project_grouped) = {
        let v = view.read(cx);
        let Some(ix) = v.term_ix(&id, cx) else { return menu };
        let t = v.terminals[ix].read(cx);
        let root = t.root();
        let same: Vec<Option<String>> = v.terminals.iter().map(|x| x.read(cx)).filter(|x| x.root() == root).map(|x| x.state.group.clone()).collect();
        let grouped = same.iter().all(|g| g.is_some() && *g == same[0]);
        let groups: Vec<(String, String, Option<String>)> = v.ws.groups.iter().map(|g| (g.id.clone(), g.name.clone(), g.color.clone())).collect();
        (t.state.color.clone(), t.state.group.clone(), groups, grouped)
    };
    let i = id.clone();
    let mut menu = menu.item(PopupMenuItem::new("Rename…").on_click(on_ws(&ws, move |v, _, cx| v.rename_terminal_by_id(&i, cx))));
    let i = id.clone();
    menu = menu.item(PopupMenuItem::new("Copy path").on_click(on_ws(&ws, move |v, _, cx| v.copy_path(&i, cx))));
    let i = id.clone();
    menu = menu.item(PopupMenuItem::new("Show in Finder").on_click(on_ws(&ws, move |v, _, cx| v.reveal_terminal(&i, cx)))).separator();

    let (w, i) = (ws.clone(), id.clone());
    let pick: PickColor = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.set_tab_color(&i, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, color.clone(), pick.clone())).separator();

    if !project_grouped {
        let i = id.clone();
        menu = menu.item(PopupMenuItem::new("Make this folder's terminals a project").on_click(on_ws(&ws, move |v, _, cx| v.group_project(&i, cx))));
    }
    let (w, i, current) = (ws.clone(), id.clone(), group.clone());
    menu = menu.submenu("Move to project", window, cx, move |mut m, _, _| {
        for (gid, name, color) in groups.iter().filter(|(gid, ..)| Some(gid) != current.as_ref()) {
            let (gid, name, color) = (gid.clone(), name.clone(), color.clone());
            let i = i.clone();
            m = m.item(
                PopupMenuItem::element(move |_, _| div().flex().items_center().gap(px(8.)).child(swatch(color.as_deref())).child(name.clone()))
                    .on_click(on_ws(&w, move |v, _, cx| v.move_to_group(&i, Some(gid.clone()), cx))),
            );
        }
        if groups.iter().any(|(gid, ..)| Some(gid) != current.as_ref()) {
            m = m.separator();
        }
        let i = i.clone();
        m.item(PopupMenuItem::new("New project…").on_click(on_ws(&w, move |v, _, cx| v.move_to_new_group(&i, cx))))
    });
    if group.is_some() {
        let i = id.clone();
        menu = menu.item(PopupMenuItem::new("Remove from project").on_click(on_ws(&ws, move |v, _, cx| v.move_to_group(&i, None, cx))));
    }
    let i = id.clone();
    menu.separator().item(PopupMenuItem::new("Close terminal").on_click(on_ws(&ws, move |v, _, cx| v.close_terminal_by_id(&i, cx))))
}

/// A project's menu: a group's, or for the terminals in no group the same items (renaming or
/// colouring them makes them a group).
fn project_menu(ws: WeakEntity<WorkspaceView>, project: Option<String>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    if let Some(gid) = project {
        return group_menu(ws, gid, menu, window, cx);
    }
    let Some(view) = ws.upgrade() else { return menu };
    let count = view.read(cx).project_members(&None, cx).len();
    let mut menu = menu.item(PopupMenuItem::new("Rename project…").on_click(on_ws(&ws, |v, _, cx| v.rename_project(None, cx))));
    menu = menu.item(PopupMenuItem::new("Copy path").on_click(on_ws(&ws, |v, _, cx| v.copy_project_path(&None, cx))));
    let w = ws.clone();
    let pick: PickColor = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.color_project(None, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, None, pick.clone()));
    menu = section_items(&ws, None, menu, window, cx);
    menu = menu.item(PopupMenuItem::new("New terminal").on_click(on_ws(&ws, |v, _, cx| v.new_terminal_in_project(None, cx))));
    close_items(&ws, None, count, menu.separator())
}

fn group_menu(ws: WeakEntity<WorkspaceView>, gid: String, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    let Some((color, count)) = ({
        let v = view.read(cx);
        v.ws.groups.iter().find(|g| g.id == gid).map(|g| (g.color.clone(), v.group_members(&gid, cx).len()))
    }) else {
        return menu;
    };
    let g = gid.clone();
    let mut menu = menu.item(PopupMenuItem::new("Rename project…").on_click(on_ws(&ws, move |v, _, cx| {
        let g = g.clone();
        v.later(cx, move |v, window, cx| v.start_rename_group(&g, window, cx));
    })));
    let g = gid.clone();
    menu = menu.item(PopupMenuItem::new("Copy path").on_click(on_ws(&ws, move |v, _, cx| v.copy_project_path(&Some(g.clone()), cx))));
    let (w, g) = (ws.clone(), gid.clone());
    let pick: PickColor = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.set_group_color(&g, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, color.clone(), pick.clone()));
    menu = section_items(&ws, Some(gid.clone()), menu, window, cx);
    let g = gid.clone();
    menu = menu.item(PopupMenuItem::new("New terminal").on_click(on_ws(&ws, move |v, _, cx| v.new_terminal_in_group(&g, cx)))).separator();
    close_items(&ws, Some(gid), count, menu)
}

/// The end of a project's menu: close its `count` terminals, which keeps the project, or close it.
fn close_items(ws: &WeakEntity<WorkspaceView>, project: Option<String>, count: usize, menu: PopupMenu) -> PopupMenu {
    let item = |label: String, remove: bool| {
        let project = project.clone();
        PopupMenuItem::new(label).on_click(on_ws(ws, move |v, _, cx| {
            let project = project.clone();
            v.later(cx, move |v, window, cx| v.close_project(project, remove, window, cx));
        }))
    };
    let terminals = match count {
        0 => None,
        1 => Some("Close terminal".to_string()),
        n => Some(format!("Close {n} terminals")),
    };
    let menu = match terminals {
        Some(label) => menu.item(item(label, false)),
        None => menu,
    };
    menu.item(item("Close project".into(), true))
}

/// A project's "Move to section" (the sections there are, and a new one) and "Remove from section".
fn section_items(ws: &WeakEntity<WorkspaceView>, project: Option<String>, mut menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    let (current, others) = {
        let v = view.read(cx);
        let current = v.section_of(&project);
        let others: Vec<(String, String)> = v.sections(cx).into_iter().filter(|s| Some(&s.id) != current.as_ref()).map(|s| (s.id, s.name)).collect();
        (current, others)
    };
    let (w, p) = (ws.clone(), project.clone());
    menu = menu.submenu("Move to section", window, cx, move |mut m, _, _| {
        for (sid, name) in &others {
            let (sid, p) = (sid.clone(), p.clone());
            m = m.item(PopupMenuItem::new(name.clone()).on_click(on_ws(&w, move |v, _, cx| v.move_to_section(p.clone(), Some(sid.clone()), cx))));
        }
        if !others.is_empty() {
            m = m.separator();
        }
        let p = p.clone();
        m.item(PopupMenuItem::new("New section…").on_click(on_ws(&w, move |v, _, cx| v.move_to_new_section(p.clone(), cx))))
    });
    if current.is_some() {
        menu = menu.item(PopupMenuItem::new("Remove from section").on_click(on_ws(ws, move |v, _, cx| v.move_to_section(project.clone(), None, cx))));
    }
    menu
}

/// A section's menu: rename it, show or hide its projects, or remove it (its projects stay).
fn section_menu(ws: WeakEntity<WorkspaceView>, sid: String, menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    let Some(collapsed) = view.read(cx).ws.sections.iter().find(|s| s.id == sid).map(|s| s.collapsed) else { return menu };
    let s = sid.clone();
    let menu = menu.item(PopupMenuItem::new("Rename section…").on_click(on_ws(&ws, move |v, _, cx| {
        let s = s.clone();
        v.later(cx, move |v, window, cx| v.start_rename_section(&s, window, cx));
    })));
    let s = sid.clone();
    let menu =
        menu.item(PopupMenuItem::new(if collapsed { "Show projects" } else { "Hide projects" }).on_click(on_ws(&ws, move |v, _, cx| v.toggle_section(&s, cx))));
    menu.separator().item(PopupMenuItem::new("Remove section").on_click(on_ws(&ws, move |v, _, cx| v.remove_section(&sid, cx))))
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own #[test] macro would replace the standard one.
    use super::{Owner, opens_empty, owner_in};
    use crate::store::{Group, Section, Workspace};
    use std::path::PathBuf;

    fn workspace() -> Workspace {
        let mut ws = Workspace::new(std::path::Path::new("/tmp/tern-ws"));
        ws.groups = vec![
            Group { id: "a1".into(), name: "argocd".into(), color: None, section: Some("s1".into()), folder: PathBuf::new(), root: None },
            Group { id: "b2".into(), name: "deploy".into(), color: None, section: Some("s1".into()), folder: PathBuf::new(), root: None },
            Group { id: "c3".into(), name: "site".into(), color: None, section: None, folder: PathBuf::new(), root: None },
            // Filed under a section that no longer exists.
            Group { id: "d4".into(), name: "old".into(), color: None, section: Some("gone".into()), folder: PathBuf::new(), root: None },
        ];
        ws.sections = vec![Section { id: "s1".into(), name: "NSDL_Deployment".into(), collapsed: false }];
        ws
    }

    #[test]
    fn a_sections_projects_share_its_pane_only_with_workspaces_on() {
        let ws = workspace();
        let g = |id: &str| Some(id.to_string());
        let shared = Owner::Workspace("s1".into());
        assert_eq!(owner_in(&ws, true, &g("a1")), shared);
        assert_eq!(owner_in(&ws, true, &g("b2")), shared);
        assert_eq!(owner_in(&ws, true, &g("c3")), Owner::Project(g("c3")), "a project in no section keeps its own");
        assert_eq!(owner_in(&ws, true, &g("d4")), Owner::Project(g("d4")), "a section that is gone is no workspace");
        assert_eq!(owner_in(&ws, true, &None), Owner::Project(None));
        assert_eq!(owner_in(&ws, false, &g("a1")), Owner::Project(g("a1")), "off, a section is only a heading");
    }

    #[test]
    fn a_window_opens_on_a_project_with_no_terminal_only_when_that_was_shown() {
        let mut ws = workspace();
        ws.terminals[0].group = Some("a1".into());
        assert_eq!(opens_empty(&ws, false), None, "a window with terminals opens on one");
        ws.shown = Some("b2".into());
        assert_eq!(opens_empty(&ws, false), Some(Owner::Project(Some("b2".into()))));
        assert_eq!(opens_empty(&ws, true), None, "its workspace has a terminal to show");
        ws.shown = Some("a1".into());
        assert_eq!(opens_empty(&ws, false), None, "that project has a terminal");
        ws.shown = None;
        ws.terminals.clear();
        assert_eq!(opens_empty(&ws, false), Some(Owner::Project(Some("a1".into()))), "no terminal at all: the first project");
        ws.groups.clear();
        assert_eq!(opens_empty(&ws, false), None, "and with no project either, it starts a terminal");
    }

    #[test]
    fn owner_keys_round_trip_and_keep_project_keys() {
        for owner in [Owner::Project(None), Owner::Project(Some("19a2b3".into())), Owner::Workspace("19a2c4".into())] {
            assert_eq!(Owner::from_key(&owner.key()), owner);
        }
        // Projects keep the keys older versions saved them under.
        assert_eq!(Owner::Project(Some("19a2b3".into())).key(), "19a2b3");
        assert_eq!(Owner::Project(None).key(), "");
        assert_eq!(Owner::Workspace("19a2c4".into()).key(), "section:19a2c4");
    }
}
