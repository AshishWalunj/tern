//! A workspace window: the terminal list, the Files and Git panels, terminals and the editor.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;

use gpui_kit::component::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, TitleBar};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{self, *};
use crate::arrange::{self, Slot};
use crate::branches::{BranchEvent, BranchPicker};
use crate::editor::{DISK_CHECK, EditorArea, EditorEvent};
use crate::explorer::{Explorer, ExplorerEvent};
use crate::git::{self, DiffBase};
use crate::gitpanel::{GitPanel, GitPanelEvent};
use crate::paths;
use crate::remote;
use crate::settings::{self, ListLayout, Settings};
use crate::settings_page::{SettingsEvent, SettingsPage};
use crate::store::{Group, Panel, Section, TAB_COLORS, TerminalState, Workspace, new_id};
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

/// Something dragged in the terminal list or the tab bar.
#[derive(Clone, Debug, PartialEq)]
enum Dragged {
    /// A project (by group id; None: the terminals in no group), or a group's header in the
    /// "list" layout.
    Project(Option<String>),
    Section(String),
    /// A tab, or a terminal's row in the "list" layout (by terminal id).
    Term(String),
}

/// What a dragged item is over: a row of the list on the left, a tab, or the space after the list.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Project(Option<String>),
    Section(String),
    Group(String),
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

pub struct WorkspaceView {
    ws: Workspace,
    terminals: Vec<Entity<TerminalView>>,
    active: Option<usize>,
    /// The terminal last shown in each project (by group id; None holds the terminals in no group).
    recent_tab: HashMap<Option<String>, String>,
    explorer: Entity<Explorer>,
    git: Entity<GitPanel>,
    branch: Entity<BranchPicker>,
    editor: Entity<EditorArea>,
    focus: FocusHandle,
    git_count: Option<usize>,
    drag: Option<Drag>,
    rename: Option<Rename>,
    /// The rows of the list on the left as last drawn, and where a dragged item would go there.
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
    /// Watches the active terminal's repository, so the panels follow changes as they happen.
    watcher: Option<RepoWatcher>,
    /// The folder last asked to watch (its repository is looked up only when it changes).
    watch_folder: Option<PathBuf>,
    watch_seq: u64,
    _watch: Option<Task<()>>,
    _subs: Vec<Subscription>,
    _disk: Task<()>,
}

impl WorkspaceView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let git = cx.new(|cx| GitPanel::new(ws.layout.git_tree, window, cx));
        let branch = cx.new(|cx| BranchPicker::new(window, cx));
        let editor = cx.new(EditorArea::new);
        let mut subs = vec![
            cx.subscribe(&explorer, |this, _, e: &ExplorerEvent, cx| match e {
                ExplorerEvent::OpenFile(p, line) => this.open_file(p.clone(), line.map(|l| (l, 1)), cx),
                // A folder in the project the file browser shows: the new terminal is in that project.
                ExplorerEvent::NewTerminal(dir) => this.new_terminal_in(dir.clone(), None, cx),
            }),
            cx.subscribe(&git, |this, _, e: &GitPanelEvent, cx| match e {
                GitPanelEvent::OpenDiff { root, file, base } => {
                    let (root, file, base) = (root.clone(), file.clone(), *base);
                    this.editor.update(cx, |ed, cx| ed.open_diff(root, file, base, cx));
                }
                GitPanelEvent::OpenFile(p) => this.open_file(p.clone(), None, cx),
                GitPanelEvent::Count(n) => {
                    this.git_count = *n;
                    cx.notify();
                }
                GitPanelEvent::Head(label) => {
                    let label = label.clone();
                    this.branch.update(cx, |b, cx| b.set_label(label, cx));
                }
                GitPanelEvent::OpenCommitDiff { root, commit, file } => {
                    let (root, commit, file) = (root.clone(), commit.clone(), file.clone());
                    this.editor.update(cx, |ed, cx| ed.open_commit_diff(root, &commit, file, cx));
                }
                GitPanelEvent::TreeView(tree) => {
                    this.ws.layout.git_tree = *tree;
                    this.save(cx);
                }
            }),
            cx.subscribe(&branch, |this, _, e: &BranchEvent, cx| match e {
                BranchEvent::Switched => {
                    // Files, status and every terminal's branch label may have changed.
                    this.refresh_panels(cx);
                    for t in &this.terminals {
                        t.update(cx, |t, cx| t.refresh_branch(cx));
                    }
                }
            }),
            cx.subscribe(&editor, |this, _, e: &EditorEvent, cx| match e {
                EditorEvent::Changed => {
                    this.save(cx);
                    cx.notify();
                }
                EditorEvent::ActiveFile(p) => {
                    let p = p.clone();
                    this.explorer.update(cx, |ex, cx| ex.set_active_file(p, cx));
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
            cx.observe_window_activation(window, |this, window, cx| {
                this.window_active = window.is_window_active();
                if this.window_active {
                    this.sync_component_accent(cx);
                    this.refresh_panels(cx);
                    this.editor.update(cx, |ed, cx| ed.check_disk(window, cx));
                    settings::check_file(cx);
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
                    this.editor.update(cx, |ed, cx| ed.check_disk(window, cx));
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
            explorer,
            git,
            branch,
            editor,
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
            watcher: None,
            watch_folder: None,
            watch_seq: 0,
            _watch: None,
            _subs: vec![],
            _disk: disk,
            ws,
        };

        // Start each saved terminal in its folder.
        let size = view.size_hint(window);
        let saved = if view.ws.terminals.is_empty() {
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
        view.activate(active, window, cx);

        let files = view.ws.open_files.clone();
        let active_file = view.ws.active_file.clone();
        view.editor.update(cx, |ed, cx| ed.restore(&files, active_file.as_ref(), window, cx));
        let git_open = view.ws.layout.panel == Some(Panel::Git);
        view.git.update(cx, |g, cx| g.set_visible(git_open, cx));
        view.started = true;
        view.save(cx);
        view
    }

    /// Terminal size before the first layout: the window size divided by a typical cell.
    fn size_hint(&self, window: &Window) -> (u16, u16) {
        let vp = window.viewport_size();
        let w = f32::from(vp.width) - self.ws.layout.rail_width - 40.;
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
                    self.sync_panels(cx);
                }
                self.save(cx);
                cx.notify();
            }
            TerminalEvent::CommandDone => {
                if is_active {
                    self.refresh_panels(cx);
                }
            }
            TerminalEvent::Exited => {
                if let Some(ix) = self.terminals.iter().position(|t| *t == term) {
                    self.remove_terminal(ix, cx);
                }
            }
            TerminalEvent::OpenFile { path, line, column } => self.open_file(path.clone(), line.map(|l| (l, column.unwrap_or(1))), cx),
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
        self.later(cx, move |this, window, cx| this.editor.update(cx, |ed, cx| ed.open(path, line, true, window, cx)));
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
        self.recent_tab.insert(group, id);
        // Showing a terminal opens its group if it was collapsed.
        if let Some(gid) = term.read(cx).state.group.clone() {
            if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
                g.collapsed = false;
            }
        }
        term.update(cx, |t, cx| t.set_visible(true, cx));
        window.focus(&term.focus_handle(cx), cx);
        self.sync_panels(cx);
        self.sync_component_accent(cx);
        self.save(cx);
        cx.notify();
    }

    /// The colour of the active terminal's project (its group), which this window uses as its
    /// accent; None for the theme's own.
    fn accent(&self, cx: &App) -> Option<theme::Token> {
        let gid = self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).state.group.clone())?;
        self.ws.groups.iter().find(|g| g.id == gid).and_then(|g| g.color.as_deref()).and_then(theme::tab_color)
    }

    /// The component library's accent (the editor's caret, switches) is one for the whole app: it
    /// follows the window in front.
    fn sync_component_accent(&self, cx: &mut Context<Self>) {
        if self.window_active {
            theme::set_component_accent(self.accent(cx), cx);
        }
    }

    /// Point the file browser and git panel at the active terminal's project.
    fn sync_panels(&mut self, cx: &mut Context<Self>) {
        let Some(term) = self.active.and_then(|i| self.terminals.get(i)) else { return };
        let root = term.read(cx).root();
        self.explorer.update(cx, |ex, cx| ex.set_root(root.clone(), cx));
        self.branch.update(cx, |b, cx| b.set_root(root.clone(), cx));
        self.git.update(cx, |g, cx| g.set_root(root.clone(), cx));
        self.watch_repo(root, cx);
    }

    /// Follow changes in the repository `folder` is in, whatever makes them.
    fn watch_repo(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if self.watch_folder.as_ref() == Some(&folder) {
            return;
        }
        self.watch_folder = Some(folder.clone());
        self.watch_seq += 1;
        let seq = self.watch_seq;
        let task = cx.background_spawn(async move { git::head(&folder).0 });
        cx.spawn(async move |this, cx| {
            let top = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.watch_seq == seq {
                    this.set_watch(top, cx);
                }
            });
        })
        .detach();
    }

    fn set_watch(&mut self, top: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.watcher.as_ref().map(|w| &w.root) == top.as_ref() {
            return;
        }
        self.watcher = None;
        self._watch = None;
        let Some(top) = top else { return };
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let Some(w) = watch::watch(&top, tx) else { return };
        self.watcher = Some(w);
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

    /// Files or git's state changed in the watched repository.
    fn on_disk_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bits = self.watcher.as_ref().map_or(0, |w| w.take());
        if bits == 0 {
            return;
        }
        let files = bits & watch::FILES != 0;
        self.git.update(cx, |g, cx| g.refresh_with(bits & watch::GIT != 0, cx));
        self.editor.update(cx, |ed, cx| {
            ed.refresh_diffs(cx);
            if files {
                ed.check_disk(window, cx);
            }
        });
        if files && self.ws.layout.panel == Some(Panel::Files) {
            self.explorer.update(cx, |ex, cx| ex.refresh_tree(cx));
        }
    }

    /// A command finished or the window came forward: files and git status may have changed.
    fn refresh_panels(&mut self, cx: &mut Context<Self>) {
        self.git.update(cx, |g, cx| g.refresh(cx));
        if self.ws.layout.panel == Some(Panel::Files) {
            self.explorer.update(cx, |ex, cx| ex.refresh(cx));
        }
    }

    /// Open a terminal after the active one, with `dir` as its own project.
    fn new_terminal_at(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let at = self.active.map(|a| a + 1).unwrap_or(self.terminals.len());
        self.add_terminal(dir, None, None, at, cx);
    }

    /// Open a terminal in `dir` after the active one, in the active terminal's project and
    /// optionally a group, and show it.
    fn new_terminal_in(&mut self, dir: PathBuf, group: Option<String>, cx: &mut Context<Self>) {
        let at = self.active.map(|a| a + 1).unwrap_or(self.terminals.len());
        let project = self.active.and_then(|i| self.terminals.get(i)).map(|t| t.read(cx).root());
        self.add_terminal(dir, project, group, at, cx);
    }

    /// Open a terminal in `dir` at position `at` in the list and show it. Its project, which the
    /// file browser and Git panel show, is `project`, or `dir` when that is None.
    fn add_terminal(&mut self, dir: PathBuf, project: Option<PathBuf>, group: Option<String>, at: usize, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let size = self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).grid_size()).unwrap_or((100, 30));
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

    fn active_group(&self, cx: &App) -> Option<String> {
        self.active.and_then(|i| self.terminals.get(i)).and_then(|t| t.read(cx).state.group.clone())
    }

    fn current_dir(&self, cx: &App) -> PathBuf {
        self.active
            .and_then(|i| self.terminals.get(i))
            .map(|t| t.read(cx).info.cwd.clone())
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
        // Dropping the view ends its shell.
        let group = self.terminals.remove(ix).read(cx).state.group.clone();
        self.prune_groups(cx);
        let was_active = self.active == Some(ix);
        // The next terminal in the same project takes its place, else the one before it in the
        // project, else the nearest one.
        let n = self.terminals.len();
        let same = |i: &usize| self.terminals[*i].read(cx).state.group == group;
        let next = (ix..n).find(same).or_else(|| (0..ix.min(n)).rev().find(same)).unwrap_or(ix.min(n.saturating_sub(1)));
        self.active = match self.active {
            _ if self.terminals.is_empty() => None,
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => Some(next),
            other => other,
        };
        if was_active {
            if let Some(a) = self.active {
                self.later(cx, move |this, window, cx| this.activate(a, window, cx));
            }
        }
        self.save(cx);
        cx.notify();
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
        if let Some(ix) = self.project_tab(project, cx) {
            let path = self.terminals[ix].read(cx).root().display().to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(path));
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

    fn create_group(&mut self, name: String) -> String {
        let used: Vec<Option<String>> = self.ws.groups.iter().map(|g| g.color.clone()).collect();
        let group = Group { id: new_id(), name, color: Some(theme::next_group_color(&used)), collapsed: false, section: None };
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
        let gid = existing.unwrap_or_else(|| self.create_group(paths::file_name(&root)));
        for i in members {
            let gid = gid.clone();
            self.terminals[i].update(cx, |t, _| t.state.group = Some(gid));
        }
        self.after_group_change(cx);
    }

    fn move_to_group(&mut self, id: &str, gid: Option<String>, cx: &mut Context<Self>) {
        if let Some(ix) = self.term_ix(id, cx) {
            self.terminals[ix].update(cx, |t, _| t.state.group = gid);
            self.after_group_change(cx);
        }
    }

    /// Start a group with this terminal, and let you name it.
    fn move_to_new_group(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.term_ix(id, cx) else { return };
        let name = paths::file_name(&self.terminals[ix].read(cx).root());
        let gid = self.create_group(name);
        self.move_to_group(id, Some(gid.clone()), cx);
        self.later(cx, move |this, window, cx| this.start_rename_group(&gid, window, cx));
    }

    fn after_group_change(&mut self, cx: &mut Context<Self>) {
        self.reorder(cx);
        self.prune_groups(cx);
        self.sync_component_accent(cx);
        self.save(cx);
        cx.notify();
    }

    /// Keep each section's projects together, and each project's terminals, where each first
    /// appears (see `arrange::tidy`).
    fn reorder(&mut self, cx: &App) {
        let slots: Vec<Slot> = self
            .terminals
            .iter()
            .map(|t| {
                let group = t.read(cx).state.group.clone();
                Slot { section: self.section_of(&group), group }
            })
            .collect();
        let order = arrange::tidy(&slots, self.tabs_layout(cx));
        self.apply_order(order);
    }

    /// Put the terminals in `order` (their current positions); the active one stays active.
    fn apply_order(&mut self, order: Vec<usize>) {
        let active = self.active.and_then(|i| self.terminals.get(i).cloned());
        self.terminals = order.into_iter().map(|i| self.terminals[i].clone()).collect();
        self.active = active.and_then(|a| self.terminals.iter().position(|t| *t == a));
    }

    /// Drop groups with no terminals left, then sections with no groups left.
    fn prune_groups(&mut self, cx: &App) {
        let used: HashSet<String> = self.terminals.iter().filter_map(|t| t.read(cx).state.group.clone()).collect();
        self.ws.groups.retain(|g| used.contains(&g.id));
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

    fn toggle_group(&mut self, gid: &str, cx: &mut Context<Self>) {
        if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
            g.collapsed = !g.collapsed;
        }
        self.save(cx);
        cx.notify();
    }

    /// Remove the group; its terminals stay open.
    fn ungroup(&mut self, gid: &str, cx: &mut Context<Self>) {
        for t in self.group_members(gid, cx) {
            t.update(cx, |t, _| t.state.group = None);
        }
        self.after_group_change(cx);
    }

    fn new_terminal_in_group(&mut self, gid: &str, cx: &mut Context<Self>) {
        self.new_terminal_in_project(Some(gid.to_string()), cx);
    }

    /// A terminal after the project's last one, in the folder of the terminal the project shows and
    /// in that terminal's project.
    fn new_terminal_in_project(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        let shown = self.project_tab(&project, cx).map(|i| self.terminals[i].read(cx));
        let dir = shown.map(|t| t.info.cwd.clone()).unwrap_or_else(|| self.current_dir(cx));
        let folder = shown.map(|t| t.root());
        let at = self.project_members(&project, cx).last().map(|&i| i + 1).unwrap_or(self.terminals.len());
        self.add_terminal(dir, folder, project, at, cx);
    }

    /// Close every terminal in a group, after asking.
    fn close_group(&mut self, gid: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_project(Some(gid.to_string()), window, cx);
    }

    /// Close every terminal in a project (a group, or the terminals in no group), after asking.
    fn close_project(&mut self, project: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let members: Vec<Entity<TerminalView>> = self.project_members(&project, cx).into_iter().map(|i| self.terminals[i].clone()).collect();
        let name = self.project_name(&project, cx);
        let running: Vec<String> = members.iter().filter_map(|t| t.read(cx).info.process.clone()).collect();
        let detail = if running.is_empty() {
            "Their shells will be ended.".to_string()
        } else {
            format!("{} still running and will be stopped.", running.join(", ") + if running.len() == 1 { " is" } else { " are" })
        };
        let n = members.len();
        let message = if n == 1 { format!("Close the terminal in {name}?") } else { format!("Close the {n} terminals in {name}?") };
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &["Close", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    for t in members {
                        if let Some(ix) = this.terminals.iter().position(|x| *x == t) {
                            this.remove_terminal(ix, cx);
                        }
                    }
                });
            }
        })
        .detach();
    }

    fn start_rename_group(&mut self, gid: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.ws.groups.iter().find(|g| g.id == gid).map(|g| g.name.clone()) else { return };
        let input = self.rename_input(name, window, cx);
        self.rename = Some(Rename::Group(gid.to_string(), input));
        cx.notify();
    }

    // ---------- projects (the list in the "tabs" layout) ----------

    fn tabs_layout(&self, cx: &App) -> bool {
        cx.global::<Settings>().file.terminal_list.layout == ListLayout::Tabs
    }

    /// Projects in list order: each group, and None for the terminals in no group.
    fn projects(&self, cx: &App) -> Vec<Option<String>> {
        let mut projects: Vec<Option<String>> = vec![];
        for t in &self.terminals {
            let g = &t.read(cx).state.group;
            if !projects.contains(g) {
                projects.push(g.clone());
            }
        }
        projects
    }

    /// Positions of a project's terminals in the list.
    fn project_members(&self, project: &Option<String>, cx: &App) -> Vec<usize> {
        (0..self.terminals.len()).filter(|&i| &self.terminals[i].read(cx).state.group == project).collect()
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
        let gid = self.create_group(name);
        for i in self.project_members(&None, cx) {
            let g = gid.clone();
            self.terminals[i].update(cx, |t, _| t.state.group = Some(g));
        }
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
        }
    }

    /// A folder as a new project, with one terminal in it, at the end of the list.
    fn add_project(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let gid = self.create_group(paths::file_name(&dir));
        self.add_terminal(dir, None, Some(gid), self.terminals.len(), cx);
    }

    /// The terminals ⌘1…⌘9 and ⇧⌘[ / ⇧⌘] move through: the whole list, or the active project's tabs.
    fn switchable(&self, cx: &App) -> Vec<usize> {
        if self.tabs_layout(cx) && self.active.is_some() { self.project_members(&self.active_group(cx), cx) } else { (0..self.terminals.len()).collect() }
    }

    fn select_nth(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        if let Some(&ix) = self.switchable(cx).get(n) {
            self.activate(ix, window, cx);
        }
    }

    // ---------- sections: headings that hold projects in the "tabs" layout's list ----------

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
        let moving = self.project_members(&project, cx);
        let anchor = sid.or(old).and_then(|s| self.section_members(&s, cx).into_iter().filter(|i| !moving.contains(i)).last());
        if let Some(a) = anchor {
            self.apply_order(arrange::move_to(self.terminals.len(), &moving, Some((a, true))));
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

    // ---------- dragging in the terminal list and the tab bar ----------

    /// Whether `dragged` can be dropped on `target`, and where: `frac` is how far down the row
    /// (or across the tab) the pointer is.
    fn drop_side(&self, dragged: &Dragged, target: &Target, frac: f32, cx: &App) -> Option<Side> {
        let half = if frac < 0.5 { Side::Before } else { Side::After };
        let group_of = |id: &str| self.term_ix(id, cx).and_then(|i| self.terminals[i].read(cx).state.group.clone());
        match (dragged, target) {
            (_, Target::End) => Some(Side::After),
            // A project next to another (joining its section) or into a section.
            (Dragged::Project(p), Target::Project(q)) => (p != q).then_some(half),
            (Dragged::Project(_), Target::Section(_)) => Some(Side::Into),
            // In the "list" layout: a group next to another group, or between terminals in no group.
            (Dragged::Project(p), Target::Group(h)) => (p.as_ref() != Some(h)).then_some(half),
            (Dragged::Project(_), Target::Term(t)) => group_of(t).is_none().then_some(half),
            // A section next to another, or next to a project in no section.
            (Dragged::Section(s), Target::Section(t)) => (s != t).then_some(half),
            (Dragged::Section(_), Target::Project(q)) => self.section_of(q).is_none().then_some(half),
            // A terminal next to another (joining its group), or into a project or group.
            (Dragged::Term(id), Target::Term(t)) => (id != t).then_some(half),
            (Dragged::Term(id), Target::Project(q)) => (group_of(id) != *q).then_some(Side::Into),
            (Dragged::Term(id), Target::Group(h)) => (group_of(id).as_ref() != Some(h)).then_some(Side::Into),
            _ => None,
        }
    }

    /// Where the dragged item would go in the list on the left (`rail`) or among the tabs, with
    /// the pointer where `e` says. Past the list's last row is `Target::End`; on the gap between
    /// two rows the last answer stays.
    fn drop_at(&self, rail: bool, e: &DragMoveEvent<Dragged>, cx: &App) -> DropAt {
        let (rows, scroll, kept, across) =
            if rail { (&self.rail_rows, &self.rail_scroll, &self.rail_drop, false) } else { (&self.tab_rows, &self.tab_scroll, &self.tab_drop, true) };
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

    /// The pointer moved while dragging: update the mark in the list on the left or the tab bar.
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
        let tabs = self.tabs_layout(cx);
        let moving: Vec<usize> = match dragged {
            Dragged::Project(p) => {
                // A project joins the section of what it is put next to.
                let sid = match &target {
                    Target::Project(q) => self.section_of(q),
                    Target::Section(s) => Some(s.clone()),
                    Target::Group(h) => self.section_of(&Some(h.clone())),
                    Target::Term(_) | Target::End => None,
                };
                let p = if self.section_of(&p) == sid { p } else { self.file_project(p, sid, cx) };
                self.project_members(&p, cx)
            }
            Dragged::Section(sid) => self.section_members(&sid, cx),
            Dragged::Term(id) => {
                let Some(ix) = self.term_ix(&id, cx) else { return };
                let current = self.terminals[ix].read(cx).state.group.clone();
                let group = match &target {
                    Target::Term(t) => self.term_ix(t, cx).and_then(|i| self.terminals[i].read(cx).state.group.clone()),
                    Target::Project(q) => q.clone(),
                    Target::Group(h) => Some(h.clone()),
                    Target::Section(_) => current.clone(),
                    // Past the end of the "tabs" layout's list it becomes a project of its own.
                    Target::End if tabs => {
                        if current.is_some() && self.project_members(&current, cx).len() == 1 {
                            self.file_project(current.clone(), None, cx)
                        } else {
                            Some(self.create_group(paths::file_name(&self.terminals[ix].read(cx).root())))
                        }
                    }
                    Target::End => None,
                };
                if group != current {
                    self.terminals[ix].update(cx, |t, _| t.state.group = group.clone());
                    if self.active == Some(ix) {
                        self.recent_tab.insert(group, id);
                    }
                }
                vec![ix]
            }
        };
        // Next to what the target shows: its first terminal, or its last.
        let span: Vec<usize> = match &target {
            Target::Project(q) => self.project_members(q, cx),
            Target::Section(s) => self.section_members(s, cx),
            Target::Group(h) => self.project_members(&Some(h.clone()), cx),
            Target::Term(t) => self.term_ix(t, cx).into_iter().collect(),
            Target::End => vec![],
        };
        let span: Vec<usize> = span.into_iter().filter(|i| !moving.contains(i)).collect();
        let to = match side {
            Side::Before => span.first().map(|&i| (i, false)),
            Side::After | Side::Into => span.last().map(|&i| (i, true)),
        };
        if to.is_some() || target == Target::End {
            self.apply_order(arrange::move_to(self.terminals.len(), &moving, to));
        }
        self.after_group_change(cx);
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

    fn on_import_code_workspace(&mut self, _: &ImportCodeWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        app::pick_code_workspace(Some(window.window_handle()), cx, move |imported, cx| {
            let _ = this.update(cx, |this, cx| this.add_imported(imported, cx));
        });
    }

    /// An imported workspace's projects, added at the end of the list with their section.
    fn add_imported(&mut self, imported: Workspace, cx: &mut Context<Self>) {
        self.ws.sections.extend(imported.sections);
        self.ws.groups.extend(imported.groups);
        for t in imported.terminals {
            self.add_terminal(t.cwd, None, t.group, self.terminals.len(), cx);
        }
        self.after_group_change(cx);
    }

    fn on_new_terminal(&mut self, _: &NewTerminal, _: &mut Window, cx: &mut Context<Self>) {
        // A new terminal opens in the same folder and the same group as the active one.
        let dir = self.current_dir(cx);
        let group = self.active_group(cx);
        self.new_terminal_in(dir, group, cx);
    }

    fn on_new_terminal_in_folder(&mut self, _: &NewTerminalInFolder, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open terminal".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(dir) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.new_terminal_at(dir, cx));
                }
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
        let editor_focused = self.editor.read(cx).contains_focus(window, cx);
        if editor_focused && !self.editor.read(cx).is_empty() {
            self.editor.update(cx, |ed, cx| ed.close_active(window, cx));
        } else if let Some(ix) = self.active {
            self.close_terminal(ix, window, cx);
        } else if !self.editor.read(cx).is_empty() {
            self.editor.update(cx, |ed, cx| ed.close_active(window, cx));
        } else {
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
        let dirty = self.editor.read(cx).dirty_names();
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
                let _ = cx.update(|cx| app::close_window(handle, cx));
            }
        })
        .detach();
        false
    }

    pub fn unsaved_count(&self, cx: &App) -> usize {
        self.editor.read(cx).dirty_names().len()
    }

    /// Open a file from the `tern` command.
    pub fn open_path(&mut self, path: PathBuf, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let path = paths::resolve(std::path::Path::new("/"), &path.to_string_lossy(), &paths::home());
        self.editor.update(cx, |ed, cx| ed.open(path, line.map(|l| (l, 1)), true, window, cx));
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
                        this.editor.update(cx, |ed, cx| ed.open(path, None, true, window, cx));
                    }
                }));
                self.settings_page = Some(page.clone());
                page
            }
        };
        let width = self.ws.layout.rail_width;
        page.update(cx, |p, _| p.nav_width = width);
        self.settings_open = true;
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
        self.settings_open = false;
        if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
            window.focus(&t.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Something else wants the screen (a new terminal, a panel, a file): leave the Settings page.
    fn leave_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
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
                    "process": t.info.process, "active": self.active == Some(i), "screen": t.screen_text(), "selection": t.selection_text(), "grid": t.grid_layout(),
                    "suggestions": suggestions, "suggested": suggested,
                })
            })
            .collect();
        let ed = self.editor.read(cx);
        serde_json::json!({
            "id": self.ws.id, "name": self.ws.name, "terminals": terminals,
            "groups": self.ws.groups.iter().map(|g| serde_json::json!({"id": g.id, "name": g.name, "color": g.color, "collapsed": g.collapsed})).collect::<Vec<_>>(),
            "projects": self.projects(cx).iter().map(|p| serde_json::json!({
                "group": p, "name": self.project_name(p, cx), "count": self.project_members(p, cx).len(),
                "active": self.active.is_some() && self.active_group(cx) == *p,
                "section": self.section_of(p).and_then(|s| self.ws.sections.iter().find(|x| x.id == s)).map(|s| s.name.clone()),
            })).collect::<Vec<_>>(),
            "sections": self.sections(cx).iter().map(|s| serde_json::json!({"id": s.id, "name": s.name, "collapsed": s.collapsed})).collect::<Vec<_>>(),
            // Rows of the list on the left and the tab bar's tabs where they were last drawn, for drags.
            "rail": self.test_rects(&self.rail_rows, &self.rail_scroll, cx),
            "tabRects": self.test_rects(&self.tab_rows, &self.tab_scroll, cx),
            "tabBar": if self.tabs_layout(cx) && self.active.is_some() {
                self.project_members(&self.active_group(cx), cx).iter().map(|&i| self.terminals[i].read(cx).tab_name()).collect::<Vec<_>>()
            } else { vec![] },
            "renaming": match &self.rename {
                Some(Rename::Terminal(..)) => "terminal",
                Some(Rename::Group(..)) => "group",
                Some(Rename::Section(..)) => "section",
                Some(Rename::Workspace(..)) => "workspace",
                None => "",
            },
            "panel": self.ws.layout.panel, "gitCount": self.git_count,
            "files": self.explorer.read(cx).row_names(), "git": self.git.read(cx).file_names(),
            "gitRows": self.git.read(cx).test_rows(), "gitInfo": self.git.read(cx).test_info(cx), "branch": self.branch.read(cx).test_state(),
            "tabs": ed.tab_names(), "activeText": ed.active_text(cx), "activeDirty": ed.active_dirty(), "activePatch": ed.active_patch(),
            // The accent as last drawn (a window sets it as it starts drawing).
            "accent": format!("#{:06x}", theme::hex(theme::AMBER)),
            "settingsPage": if self.settings_open { self.settings_page.as_ref().map(|p| p.read(cx).section().key()) } else { None },
        })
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
                    Target::Group(g) => ("group", self.ws.groups.iter().find(|x| &x.id == g).map(|x| x.name.clone()).unwrap_or_default()),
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
                    "toggle_group" => gid.iter().for_each(|g| self.toggle_group(g, cx)),
                    "group_color" => gid.iter().for_each(|g| self.set_group_color(g, value.clone(), cx)),
                    "ungroup" => gid.iter().for_each(|g| self.ungroup(g, cx)),
                    "new_in_group" => gid.iter().for_each(|g| self.new_terminal_in_group(g, cx)),
                    _ => return serde_json::json!({"error": "unknown tab op"}),
                }
                ok
            }
            "project" => {
                // Projects: "new" (a folder, as ⌘N adds one), "import" (a .code-workspace); by place in the list, "select", "rename",
                // "color" (value), "copy_path" and "new_terminal", as the project's row and its menu do.
                match req["op"].as_str().unwrap_or("") {
                    "new" => match req["path"].as_str() {
                        Some(p) => self.add_project(PathBuf::from(p), cx),
                        None => return serde_json::json!({"error": "path missing"}),
                    },
                    // A .code-workspace file, as File → Import VS Code / Cursor workspace… adds it after its picker.
                    "import" => match req["path"].as_str().map(|p| Workspace::from_code_workspace(std::path::Path::new(p))) {
                        Some(Ok(imported)) => self.add_imported(imported, cx),
                        Some(Err(e)) => return serde_json::json!({"error": e.to_string()}),
                        None => return serde_json::json!({"error": "path missing"}),
                    },
                    op @ ("select" | "rename" | "color" | "copy_path" | "new_terminal" | "new_section" | "to_section") => {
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
                            "to_section" => {
                                let sid = req["value"].as_u64().and_then(|n| self.sections(cx).get(n as usize).map(|s| s.id.clone()));
                                self.move_to_section(p, sid, cx);
                            }
                            _ => self.new_terminal_in_project(p, cx),
                        }
                    }
                    op @ ("toggle_section" | "rename_section" | "remove_section") => {
                        // As a section's header and its menu do, by its place in the list.
                        let ix = req["section"].as_u64().unwrap_or(0) as usize;
                        let Some(sid) = self.sections(cx).get(ix).map(|s| s.id.clone()) else { return serde_json::json!({"error": "no such section"}) };
                        match op {
                            "toggle_section" => self.toggle_section(&sid, cx),
                            "rename_section" => self.start_rename_section(&sid, window, cx),
                            _ => self.remove_section(&sid, cx),
                        }
                    }
                    _ => return serde_json::json!({"error": "unknown project op"}),
                }
                ok
            }
            "settings_page" => {
                // The Settings page: "open", "close", or one of SettingsPage::test_op's.
                let op = req["op"].as_str().unwrap_or("").to_string();
                let arg = req["value"].clone();
                match op.as_str() {
                    "open" => self.open_settings_page(window, cx),
                    "close" => self.close_settings(window, cx),
                    _ => match self.settings_page.clone() {
                        Some(p) => p.update(cx, |p, cx| p.test_op(&op, &arg, cx)),
                        None => return serde_json::json!({"error": "the settings page is not open"}),
                    },
                }
                ok
            }
            "editor_set" => {
                let text = req["text"].as_str().unwrap_or("").to_string();
                self.editor.update(cx, |ed, cx| ed.set_active_text(text, window, cx));
                ok
            }
            "git_open" => {
                let name = req["path"].as_str().unwrap_or("");
                let base = match req["staged"].as_bool() {
                    Some(true) => DiffBase::Staged,
                    Some(false) => DiffBase::Unstaged,
                    None => DiffBase::All,
                };
                match self.git.read(cx).find(name) {
                    Some((root, file)) => {
                        self.editor.update(cx, |ed, cx| ed.open_diff(root, file, base, cx));
                        ok
                    }
                    None => serde_json::json!({"error": "no such changed file"}),
                }
            }
            "git" => {
                // The Git panel: see GitPanel::test_op.
                let op = req["op"].as_str().unwrap_or("").to_string();
                let arg = req["value"].clone();
                self.git.update(cx, |g, cx| g.test_op(&op, &arg, window, cx));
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
                // The file browser: "search" (text), "new_file" / "new_folder" (dir, default the root), "name" (text).
                let text = req["text"].as_str().unwrap_or("").to_string();
                let dir = req["dir"].as_str().map(PathBuf::from);
                let op = req["op"].as_str().unwrap_or("").to_string();
                self.explorer.update(cx, |ex, cx| match op.as_str() {
                    "search" => ex.set_search_text(&text, window, cx),
                    "new_file" | "new_folder" => {
                        if let Some(dir) = dir.or_else(|| ex.root()) {
                            ex.start_create(dir, op == "new_folder", window, cx);
                        }
                    }
                    "name" => ex.set_create_name(&text, window, cx),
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
                    "toggle_files" => self.toggle_panel(Panel::Files, window, cx),
                    "toggle_git" => self.toggle_panel(Panel::Git, window, cx),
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
        self.editor.update(cx, |ed, cx| ed.save_active(window, cx));
        // Saving settings.json here applies it at once.
        settings::check_file_now(cx);
    }

    fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        self.ws.layout.panel = if self.ws.layout.panel == Some(panel) { None } else { Some(panel) };
        let git_open = self.ws.layout.panel == Some(Panel::Git);
        self.git.update(cx, |g, cx| g.set_visible(git_open, cx));
        match self.ws.layout.panel {
            Some(Panel::Files) => self.explorer.update(cx, |ex, cx| ex.refresh(cx)),
            Some(Panel::Git) => self.git.update(cx, |g, cx| g.refresh(cx)),
            None => {
                if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
                    window.focus(&t.focus_handle(cx), cx);
                }
            }
        }
        self.save(cx);
        cx.notify();
    }

    fn focus_terminal(&mut self, _: &FocusTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
            window.focus(&t.focus_handle(cx), cx);
        }
    }

    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(cx);
        let list = self.switchable(cx);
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
        let tabs = self.tabs_layout(cx);
        let (id, name) = {
            let t = term.read(cx);
            (t.state.id.clone(), if tabs { t.tab_name() } else { t.display_name() })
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
                if let Some(g) = self.ws.groups.iter_mut().find(|g| g.id == gid) {
                    if !name.is_empty() {
                        g.name = name;
                    }
                }
            }
            Rename::Section(sid, input) => {
                let name = input.read(cx).value().trim().to_string();
                if let Some(s) = self.ws.sections.iter_mut().find(|s| s.id == sid) {
                    if !name.is_empty() {
                        s.name = name;
                    }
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
        if let Some(t) = self.active.and_then(|i| self.terminals.get(i)) {
            window.focus(&t.focus_handle(cx), cx);
        }
        self.save(cx);
        cx.notify();
    }

    // ---------- saving ----------

    fn snapshot(&mut self, cx: &mut Context<Self>) -> Workspace {
        let terminals: Vec<TerminalState> =
            self.terminals.iter().map(|t| t.update(cx, |t, _| TerminalState { cwd: t.saved_cwd(), ..t.state.clone() })).collect();
        let ed = self.editor.read(cx);
        let mut ws = self.ws.clone();
        ws.folder = terminals.first().map(|t| t.project.clone()).unwrap_or(ws.folder);
        ws.active_terminal_id = self.active.and_then(|i| terminals.get(i)).map(|t| t.id.clone());
        ws.terminals = terminals;
        ws.open_files = ed.open_files();
        ws.active_file = ed.active_file();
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

    fn render_titlebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.ws.layout.panel;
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
        TitleBar::new()
            .h(px(40.))
            .bg(c(theme::RAIL))
            .border_b_1()
            .border_color(c(theme::LINE))
            .child(div().flex().items_center().min_w_0().pl(px(4.)).child(name))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pr(px(10.))
                    .child(self.branch.clone())
                    .child(
                        ui::titlebar_button("files-btn", "icons/folder.svg", "Files", panel == Some(Panel::Files))
                            .tooltip(ui::tooltip("Files (⌘B)"))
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
                                Some(n) => format!("Git status: {n} changed file{} (⇧⌘G)", if n == 1 { "" } else { "s" }),
                                None => "Git status (⇧⌘G)".to_string(),
                            }))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Git, window, cx))),
                    )
                    .child(remote::button()),
            )
            .into_any_element()
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.tabs_layout(cx);
        let (targets, rows): (Vec<Target>, Vec<AnyElement>) = if tabs { self.project_rows(cx) } else { self.list_rows(cx) }.into_iter().unzip();
        self.rail_rows = targets;
        let end_mark = matches!(self.rail_drop, Some((Target::End, _)));
        let new_button = div()
            .id(if tabs { "new-project" } else { "new-term" })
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
            .tooltip(ui::tooltip(if tabs { "Add a folder as a project (⌘N)" } else { "New terminal in the same folder (⌘T)" }))
            .on_click(cx.listener(
                move |this, _, window, cx| {
                    if tabs { this.on_new_project(&NewProject, window, cx) } else { this.on_new_terminal(&NewTerminal, window, cx) }
                },
            ))
            .child(ui::icon("icons/plus.svg", 16.))
            .child(if tabs { "New project" } else { "New terminal" });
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
            .children(crate::update::banner(cx))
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
                    .when(!tabs, |d| {
                        d.child(
                            ui::icon_button("add-project", "icons/folder-plus.svg", "Add a folder as a project (⌘N)")
                                .on_click(cx.listener(|this, _, window, cx| this.on_new_project(&NewProject, window, cx))),
                        )
                    })
                    .child({
                        let update = crate::update::needs_attention(cx);
                        ui::icon_button(
                            "rail-settings",
                            "icons/settings.svg",
                            if update { "Settings (⌘,): a new version is available" } else { "Settings (⌘,)" },
                        )
                        .relative()
                        .when(update, |d| d.child(div().absolute().top(px(3.)).right(px(3.)).size(px(7.)).rounded_full().bg(c(theme::AMBER))))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_settings_page(window, cx);
                            if update {
                                this.show_settings_section(crate::settings_page::Section::Updates, cx);
                            }
                        }))
                    }),
            )
            .into_any_element()
    }

    /// The "list" layout's rows: terminals in order; a group's header comes where its first terminal
    /// is, its members under it, and a section's heading before its first group.
    fn list_rows(&mut self, cx: &mut Context<Self>) -> Vec<(Target, AnyElement)> {
        let mut seen = HashSet::new();
        let mut rows: Vec<(Target, AnyElement)> = vec![];
        for ix in 0..self.terminals.len() {
            let gid = self.terminals[ix].read(cx).state.group.clone();
            match gid.and_then(|g| self.ws.groups.iter().find(|x| x.id == g).cloned()) {
                Some(group) => {
                    if !seen.insert(group.id.clone()) {
                        continue;
                    }
                    let members: Vec<usize> =
                        (0..self.terminals.len()).filter(|&j| self.terminals[j].read(cx).state.group.as_deref() == Some(&group.id)).collect();
                    let has_active = self.active.is_some_and(|a| members.contains(&a));
                    // A section's heading comes before its first group; a hidden section hides its groups.
                    let in_section = group.section.as_ref().is_some_and(|s| self.ws.sections.iter().any(|x| &x.id == s));
                    if let Some(section) = group.section.as_ref().and_then(|s| self.ws.sections.iter().find(|x| &x.id == s).cloned()) {
                        if seen.insert(section.id.clone()) {
                            let terms = self.section_members(&section.id, cx);
                            let groups: HashSet<_> = terms.iter().filter_map(|&j| self.terminals[j].read(cx).state.group.clone()).collect();
                            let active_in = self.active.is_some_and(|a| terms.contains(&a));
                            rows.push((Target::Section(section.id.clone()), self.section_header(&section, groups.len(), active_in, cx)));
                        }
                        if section.collapsed {
                            continue;
                        }
                    }
                    let start = rows.len();
                    rows.push((Target::Group(group.id.clone()), self.group_header(&group, members.len(), has_active, cx)));
                    if !group.collapsed {
                        for j in members {
                            rows.push((Target::Term(self.terminals[j].read(cx).state.id.clone()), self.term_item(j, Some(&group), cx)));
                        }
                    }
                    // Under a section: indented, with a guide line down the left, as children of its heading.
                    if in_section {
                        for (_, row) in &mut rows[start..] {
                            let inner = std::mem::replace(row, div().into_any_element());
                            *row = div()
                                .relative()
                                .pl(px(14.))
                                .child(div().absolute().left(px(11.)).top_0().bottom_0().w(px(1.)).bg(c(theme::LINE_STRONG)))
                                .child(inner)
                                .into_any_element();
                        }
                    }
                }
                None => rows.push((Target::Term(self.terminals[ix].read(cx).state.id.clone()), self.term_item(ix, None, cx))),
            }
        }
        rows
    }

    /// The "tabs" layout's rows: projects in order; a section's header comes where its first
    /// project is, its projects under it.
    fn project_rows(&mut self, cx: &mut Context<Self>) -> Vec<(Target, AnyElement)> {
        let active = self.active.map(|_| self.active_group(cx));
        let projects = self.projects(cx);
        let mut seen = HashSet::new();
        let mut rows: Vec<(Target, AnyElement)> = vec![];
        for p in &projects {
            match self.section_of(p).and_then(|s| self.ws.sections.iter().find(|x| x.id == s).cloned()) {
                Some(section) => {
                    if !seen.insert(section.id.clone()) {
                        continue;
                    }
                    let members: Vec<&Option<String>> = projects.iter().filter(|q| self.section_of(q).as_deref() == Some(&section.id)).collect();
                    let has_active = active.as_ref().is_some_and(|a| members.contains(&a));
                    rows.push((Target::Section(section.id.clone()), self.section_header(&section, members.len(), has_active, cx)));
                    if !section.collapsed {
                        for q in members {
                            rows.push((Target::Project(q.clone()), self.project_item(q, active.as_ref() == Some(q), true, cx)));
                        }
                    }
                }
                None => rows.push((Target::Project(p.clone()), self.project_item(p, active.as_ref() == Some(p), false, cx))),
            }
        }
        rows
    }

    /// A section's heading in the "tabs" layout's list. A click shows or hides its projects.
    fn section_header(&self, section: &Section, count: usize, has_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let sid = section.id.clone();
        let renaming = matches!(&self.rename, Some(Rename::Section(rid, _)) if *rid == sid);
        let name: AnyElement = match &self.rename {
            Some(Rename::Section(rid, input)) if *rid == sid => Input::new(input).small().into_any_element(),
            _ => div().truncate().child(section.name.clone()).into_any_element(),
        };
        let (click_sid, menu_sid, more_sid, label) = (sid.clone(), sid.clone(), sid.clone(), section.name.clone());
        let more_weak = weak.clone();
        let header = div()
            .id(SharedString::from(format!("section-{sid}")))
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .mt(px(8.))
            .mb(px(2.))
            .pl(px(6.))
            .pr(px(32.))
            .rounded(px(6.))
            .text_size(px(14.))
            .font_weight(FontWeight::BOLD)
            .text_color(c(theme::TEXT))
            .hover(|s| s.bg(c(theme::HOVER)))
            // A hidden section holding the active project shows where you are.
            .when(has_active && section.collapsed, |d| {
                d.bg(c(theme::RAISED))
                    .text_color(c(theme::TEXT))
                    .child(div().absolute().left_0().top(px(6.)).bottom(px(6.)).w(px(3.)).rounded(px(2.)).bg(c(theme::AMBER)))
            })
            .tooltip(ui::tooltip(if section.collapsed { "Show this section's projects" } else { "Hide this section's projects" }))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_section(&click_sid, window, cx);
                } else {
                    this.toggle_section(&click_sid, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Section(sid.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(div().text_color(c(theme::FAINT)).child(ui::icon(if section.collapsed { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" }, 12.)))
            .child(div().flex_1().min_w_0().child(name))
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

    /// A project in the "tabs" layout's list: its name, how many terminals it has, and the folder,
    /// branch and running programs of the terminal it shows. Under a section it is indented.
    fn project_item(&self, project: &Option<String>, active: bool, in_section: bool, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let list = cx.global::<Settings>().file.terminal_list.clone();
        let members = self.project_members(project, cx);
        let Some(shown) = self.project_tab(project, cx).map(|i| self.terminals[i].read(cx)) else { return div().into_any_element() };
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
        let folder = list.show_folder.then(|| paths::abbreviate(&shown.info.cwd, &home, 2));
        let branch = shown.info.branch.clone().filter(|_| list.show_branch);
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
                .when(!running.is_empty(), |d| d.child(div().flex_none().truncate().text_color(c(theme::AMBER)).child(running.join(", "))))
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
            .tooltip(ui::tooltip(paths::tildify(&shown.info.cwd, &home)))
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
                    .child(div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(members.len().to_string())),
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

    /// The "tabs" layout's row above the terminal: the active project's terminals, and a button for
    /// another one.
    fn render_tab_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let members = if self.active.is_some() { self.project_members(&self.active_group(cx), cx) } else { vec![] };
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
            .child(
                ui::icon_button("tab-new", "icons/plus.svg", "New terminal in the same folder (⌘T)")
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
        let tip = format!("{}{}", paths::tildify(&t.info.cwd, &home), if n < 9 { format!("  (⌘{})", n + 1) } else { String::new() });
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
            .when(!renaming, |d| d.on_drag(Dragged::Term(id.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(name)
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
                    .tooltip(ui::tooltip("Close terminal (⌘W)"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_terminal(ix, window, cx);
                    }))
                    .child(ui::icon("icons/close.svg", 13.)),
            )
            .context_menu(move |m, w, cx| terminal_menu(weak.clone(), menu_id.clone(), m, w, cx))
            .into_any_element()
    }

    fn term_item(&self, ix: usize, group: Option<&Group>, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let weak = cx.entity().downgrade();
        let list = cx.global::<Settings>().file.terminal_list.clone();
        let t = self.terminals[ix].read(cx);
        let id = t.state.id.clone();
        let active = self.active == Some(ix);
        let name: AnyElement = match &self.rename {
            Some(Rename::Terminal(rid, input)) if *rid == t.state.id => Input::new(input).small().into_any_element(),
            _ => div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { c(theme::TEXT) } else { c(theme::TEXT_SOFT) })
                .child(t.display_name())
                .into_any_element(),
        };
        let tip = format!("{}{}", paths::tildify(&t.info.cwd, &home), if ix < 9 { format!("  (⌘{})", ix + 1) } else { String::new() });
        // A coloured terminal's whole row is tinted; stronger on hover and when it is the active one.
        let tint = t.state.color.as_deref().and_then(theme::tab_color);
        let k = list.color_strength;
        let (bg_idle, bg_hover, bg_active) = match tint {
            Some(tk) => (Some(theme::ca(tk, k)), theme::ca(tk, (k * 1.45).min(1.)), theme::ca(tk, (k * 2.).min(1.))),
            None => (None, c(theme::HOVER), c(theme::RAISED)),
        };
        let branch = t.info.branch.clone().filter(|_| list.show_branch);
        let process = t.info.process.clone().filter(|_| list.show_program);
        let folder = list.show_folder.then(|| paths::abbreviate(&t.info.cwd, &home, 2));
        let compact = folder.is_none() && branch.is_none() && process.is_none();
        let meta = (branch.is_some() || process.is_some()).then(|| {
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
                .when_some(process, |d, p| d.child(div().flex_none().text_color(c(theme::AMBER)).child(p)))
        });
        let guide = group.map(|g| g.color.as_deref().and_then(theme::tab_color).unwrap_or(theme::MUTED));
        let (top, bar) = if compact { (5., 7.) } else { (7., 9.) };
        let menu_id = id.clone();
        let more_id = id.clone();
        let more_weak = weak.clone();
        let renaming = matches!(&self.rename, Some(Rename::Terminal(rid, _)) if *rid == id);
        let label = t.display_name();
        let row = div()
            .id(SharedString::from(format!("term-item-{id}")))
            .group("term-item")
            .relative()
            .px(px(13.))
            .py(px(if compact { 6. } else { 8. }))
            .pr(px(48.))
            .mb(px(2.))
            .rounded(px(7.))
            .when(group.is_some(), |d| d.ml(px(12.)))
            .when_some(guide, |d, tk| d.child(div().absolute().left(px(-7.)).top(px(2.)).bottom(px(2.)).w(px(2.)).rounded(px(1.)).bg(theme::ca(tk, 0.55))))
            .when_some(bg_idle.filter(|_| !active), |d, bg| d.bg(bg))
            .when(active, |d| d.bg(bg_active).child(div().absolute().left_0().top(px(bar)).bottom(px(bar)).w(px(3.)).rounded(px(2.)).bg(c(theme::AMBER))))
            .when(!active, |d| d.hover(move |s| s.bg(bg_hover)))
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_terminal(ix, window, cx);
                } else {
                    this.activate(ix, window, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Term(id.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(name)
            .children(folder.map(|f| div().mt(px(1.)).truncate().text_size(px(12.)).text_color(c(theme::MUTED)).child(f)))
            .children(meta);
        drop_mark(row, mark(&self.rail_drop, &Target::Term(id.clone())), false)
            .child(
                div()
                    .id(SharedString::from(format!("term-close-{id}")))
                    .absolute()
                    .top(px(top))
                    .right(px(27.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .invisible()
                    .group_hover("term-item", |s| s.visible())
                    .hover(|s| s.bg(c(theme::LINE_STRONG)))
                    .tooltip(ui::tooltip("Close terminal"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_terminal(ix, window, cx);
                    }))
                    .child(ui::icon("icons/close.svg", 14.)),
            )
            .child(
                div().absolute().top(px(top - 1.)).right(px(5.)).child(
                    Button::new(SharedString::from(format!("term-more-{id}")))
                        .icon(IconName::Ellipsis)
                        .ghost()
                        .xsmall()
                        .tooltip("More")
                        .dropdown_menu(move |m, w, cx| terminal_menu(more_weak.clone(), more_id.clone(), m, w, cx)),
                ),
            )
            .context_menu(move |m, w, cx| terminal_menu(weak.clone(), menu_id.clone(), m, w, cx))
            .into_any_element()
    }

    fn group_header(&self, group: &Group, count: usize, has_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let gid = group.id.clone();
        let dot = group.color.as_deref().and_then(theme::tab_color).unwrap_or(theme::MUTED);
        let name: AnyElement = match &self.rename {
            Some(Rename::Group(rid, input)) if *rid == group.id => Input::new(input).small().into_any_element(),
            _ => div().truncate().font_weight(FontWeight::SEMIBOLD).child(group.name.clone()).into_any_element(),
        };
        let click_gid = gid.clone();
        let menu_gid = gid.clone();
        let more_gid = gid.clone();
        let more_weak = weak.clone();
        let renaming = matches!(&self.rename, Some(Rename::Group(rid, _)) if *rid == gid);
        let label = group.name.clone();
        let header = div()
            .id(SharedString::from(format!("group-{gid}")))
            .relative()
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(30.))
            .mt(px(4.))
            .mb(px(2.))
            .pl(px(8.))
            .pr(px(32.))
            .rounded(px(7.))
            .text_size(px(12.5))
            .hover(|s| s.bg(c(theme::HOVER)))
            // A collapsed group holding the active terminal shows where you are.
            .when(has_active && group.collapsed, |d| {
                d.bg(c(theme::RAISED)).child(div().absolute().left_0().top(px(7.)).bottom(px(7.)).w(px(3.)).rounded(px(2.)).bg(c(theme::AMBER)))
            })
            .tooltip(ui::tooltip(if group.collapsed { "Show this group's terminals" } else { "Hide this group's terminals" }))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() >= 2 {
                    this.start_rename_group(&click_gid, window, cx);
                } else {
                    this.toggle_group(&click_gid, cx);
                }
            }))
            .when(!renaming, |d| d.on_drag(Dragged::Project(Some(gid.clone())), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at))))
            .child(div().text_color(c(theme::FAINT)).child(ui::icon(if group.collapsed { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" }, 12.)))
            .child(div().size(px(9.)).flex_none().rounded_full().bg(c(dot)))
            .child(div().flex_1().min_w_0().child(name))
            .child(div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(count.to_string()));
        drop_mark(header, mark(&self.rail_drop, &Target::Group(gid.clone())), false)
            .child(
                div().absolute().top(px(4.)).right(px(5.)).child(
                    Button::new(SharedString::from(format!("group-more-{gid}")))
                        .icon(IconName::Ellipsis)
                        .ghost()
                        .xsmall()
                        .tooltip("More")
                        .dropdown_menu(move |m, w, cx| group_menu(more_weak.clone(), more_gid.clone(), m, w, cx)),
                ),
            )
            .context_menu(move |m, w, cx| group_menu(weak.clone(), menu_gid.clone(), m, w, cx))
            .into_any_element()
    }

    fn start_drag(&mut self, kind: &'static str, e: &MouseDownEvent, window: &Window) {
        let x = f32::from(e.position.x);
        let l = &self.ws.layout;
        self.drag = Some(match kind {
            "rail" => Drag::Rail { x0: x, w0: l.rail_width },
            "panel" => Drag::Panel { x0: x, w0: l.panel_width },
            _ => {
                let used = l.rail_width + if l.panel.is_some() { l.panel_width + 5. } else { 0. } + 10.;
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before anything is drawn: this window's accent is its project's colour.
        theme::set_accent(self.accent(cx));
        if !cx.has_active_drag() {
            // A drag let go outside the list or the tab bar leaves no mark behind.
            self.rail_drop = None;
            self.tab_drop = None;
        }
        let layout = self.ws.layout.clone();
        let terminal: AnyElement = match self.active.and_then(|i| self.terminals.get(i)) {
            Some(t) => t.clone().into_any_element(),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .text_color(c(theme::MUTED))
                .child("No terminals open.")
                .child(ui::text_button("empty-new", "New terminal").on_click(cx.listener(|this, _, _, cx| {
                    let dir = this.current_dir(cx);
                    this.new_terminal_at(dir, cx);
                })))
                .into_any_element(),
        };
        let terminal = if self.tabs_layout(cx) {
            div().size_full().flex().flex_col().child(self.render_tab_bar(cx)).child(div().flex_1().min_h_0().child(terminal)).into_any_element()
        } else {
            terminal
        };
        let has_editor = !self.editor.read(cx).is_empty();
        let titlebar = self.render_titlebar(cx);
        let rail = self.render_rail(cx);
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(c(theme::BG))
            .text_color(c(theme::TEXT))
            .text_size(px(13.))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_new_terminal_in_folder))
            .on_action(cx.listener(Self::on_new_project))
            .on_action(cx.listener(Self::on_import_code_workspace))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_close_window))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::focus_terminal))
            .on_action(cx.listener(|this, _: &ToggleFiles, window, cx| this.toggle_panel(Panel::Files, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleGit, window, cx| this.toggle_panel(Panel::Git, window, cx)))
            .on_action(cx.listener(|this, _: &NextTerminal, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTerminal, window, cx| this.cycle(-1, window, cx)))
            .on_action(cx.listener(|this, a: &SelectTerminal, window, cx| this.select_nth(a.index, window, cx)))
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
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        this.save(cx);
                    }
                }),
            )
            .child(titlebar)
            .when_some(self.settings_page.clone().filter(|_| self.settings_open), |d, page| d.child(div().flex_1().min_h_0().child(page)))
            .when(!self.settings_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(rail)
                        .child(
                            ui::splitter("split-rail").on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, _| this.start_drag("rail", e, window))),
                        )
                        .when(layout.panel.is_some(), |d| {
                            d.child(div().w(px(layout.panel_width)).h_full().flex_none().bg(c(theme::RAIL)).child(match layout.panel {
                                Some(Panel::Git) => self.git.clone().into_any_element(),
                                _ => self.explorer.clone().into_any_element(),
                            }))
                            .child(
                                ui::splitter("split-panel")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, _| this.start_drag("panel", e, window))),
                            )
                        })
                        .child(div().flex().flex_1().min_w_0().h_full().child(div().flex_1().min_w(px(200.)).h_full().child(terminal)).when(has_editor, |d| {
                            d.child(
                                ui::splitter("split-editor")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, _| this.start_drag("editor", e, window))),
                            )
                            .child(div().w(relative(layout.editor_fraction)).min_w(px(240.)).h_full().flex_none().child(self.editor.clone()))
                        })),
                )
            })
    }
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

/// "None" and each colour, with a swatch; the current one is checked.
fn color_items(mut menu: PopupMenu, current: Option<String>, pick: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>) -> PopupMenu {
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

/// The terminal list's settings button: list or tabs, what each row shows, the theme, and the
/// settings file.
fn terminal_menu(ws: WeakEntity<WorkspaceView>, id: String, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    // In the "tabs" layout a group is a project in the list on the left.
    let tabs = cx.global::<Settings>().file.terminal_list.layout == ListLayout::Tabs;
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
    let pick: Rc<dyn Fn(Option<String>, &mut Window, &mut App)> = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.set_tab_color(&i, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, color.clone(), pick.clone())).separator();

    if !project_grouped {
        let i = id.clone();
        let label = if tabs { "Make this folder's terminals a project" } else { "Group this project's terminals" };
        menu = menu.item(PopupMenuItem::new(label).on_click(on_ws(&ws, move |v, _, cx| v.group_project(&i, cx))));
    }
    let (w, i, current) = (ws.clone(), id.clone(), group.clone());
    menu = menu.submenu(if tabs { "Move to project" } else { "Move to group" }, window, cx, move |mut m, _, _| {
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
        m.item(PopupMenuItem::new(if tabs { "New project…" } else { "New group…" }).on_click(on_ws(&w, move |v, _, cx| v.move_to_new_group(&i, cx))))
    });
    if group.is_some() {
        let i = id.clone();
        let label = if tabs { "Remove from project" } else { "Remove from group" };
        menu = menu.item(PopupMenuItem::new(label).on_click(on_ws(&ws, move |v, _, cx| v.move_to_group(&i, None, cx))));
    }
    let i = id.clone();
    menu.separator().item(PopupMenuItem::new("Close terminal").on_click(on_ws(&ws, move |v, _, cx| v.close_terminal_by_id(&i, cx))))
}

/// A project's menu in the "tabs" layout: a group's, or for the terminals in no group the same
/// items (renaming or colouring them makes them a group).
fn project_menu(ws: WeakEntity<WorkspaceView>, project: Option<String>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    if let Some(gid) = project {
        return group_menu(ws, gid, menu, window, cx);
    }
    let Some(view) = ws.upgrade() else { return menu };
    let count = view.read(cx).project_members(&None, cx).len();
    let mut menu = menu.item(PopupMenuItem::new("Rename project…").on_click(on_ws(&ws, |v, _, cx| v.rename_project(None, cx))));
    menu = menu.item(PopupMenuItem::new("Copy path").on_click(on_ws(&ws, |v, _, cx| v.copy_project_path(&None, cx))));
    let w = ws.clone();
    let pick: Rc<dyn Fn(Option<String>, &mut Window, &mut App)> = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.color_project(None, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, None, pick.clone()));
    menu = section_items(&ws, None, menu, window, cx);
    menu = menu.item(PopupMenuItem::new("New terminal").on_click(on_ws(&ws, |v, _, cx| v.new_terminal_in_project(None, cx))));
    let label = if count == 1 { "Close terminal".to_string() } else { format!("Close {count} terminals") };
    menu.separator().item(PopupMenuItem::new(label).on_click(on_ws(&ws, |v, _, cx| v.later(cx, |v, window, cx| v.close_project(None, window, cx)))))
}

fn group_menu(ws: WeakEntity<WorkspaceView>, gid: String, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(view) = ws.upgrade() else { return menu };
    let Some((color, collapsed, count)) = ({
        let v = view.read(cx);
        v.ws.groups.iter().find(|g| g.id == gid).map(|g| (g.color.clone(), g.collapsed, v.group_members(&gid, cx).len()))
    }) else {
        return menu;
    };
    let tabs = cx.global::<Settings>().file.terminal_list.layout == ListLayout::Tabs;
    let g = gid.clone();
    let mut menu = menu.item(PopupMenuItem::new(if tabs { "Rename project…" } else { "Rename group…" }).on_click(on_ws(&ws, move |v, _, cx| {
        let g = g.clone();
        v.later(cx, move |v, window, cx| v.start_rename_group(&g, window, cx));
    })));
    if tabs {
        let g = gid.clone();
        menu = menu.item(PopupMenuItem::new("Copy path").on_click(on_ws(&ws, move |v, _, cx| v.copy_project_path(&Some(g.clone()), cx))));
    }
    let (w, g) = (ws.clone(), gid.clone());
    let pick: Rc<dyn Fn(Option<String>, &mut Window, &mut App)> = Rc::new(move |color, _, cx| {
        let _ = w.update(cx, |v, cx| v.set_group_color(&g, color, cx));
    });
    menu = menu.submenu("Colour", window, cx, move |m, _, _| color_items(m, color.clone(), pick.clone()));
    if tabs {
        menu = section_items(&ws, Some(gid.clone()), menu, window, cx);
    }
    let g = gid.clone();
    let label = if tabs { "New terminal" } else { "New terminal in group" };
    menu = menu.item(PopupMenuItem::new(label).on_click(on_ws(&ws, move |v, _, cx| v.new_terminal_in_group(&g, cx))));
    if !tabs {
        let g = gid.clone();
        menu = menu
            .item(PopupMenuItem::new(if collapsed { "Show terminals" } else { "Hide terminals" }).on_click(on_ws(&ws, move |v, _, cx| v.toggle_group(&g, cx))));
        let g = gid.clone();
        menu = menu.separator().item(PopupMenuItem::new("Ungroup").on_click(on_ws(&ws, move |v, _, cx| v.ungroup(&g, cx))));
    } else {
        menu = menu.separator();
    }
    let g = gid.clone();
    let label = if count == 1 { "Close terminal".to_string() } else { format!("Close {count} terminals") };
    menu.item(PopupMenuItem::new(label).on_click(on_ws(&ws, move |v, _, cx| {
        let g = g.clone();
        v.later(cx, move |v, window, cx| v.close_group(&g, window, cx));
    })))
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
