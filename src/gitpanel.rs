//! The Git panel for the active terminal's repository. Changes: a commit message box with Commit and
//! Commit & Push, then every changed file in one list or folder tree. Click a file to see its changes.
//! Hover a file to stage, unstage or revert it. History: commits of every branch with a graph; click a
//! commit for its files (in the same list or tree), and a file for what the commit changed in it. In a
//! workspace each repository's panel is drawn as a block instead (see repos.rs): a row with its name,
//! branch, pull and push, and its changes under it.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::conflict;
use crate::git::{self, Code, Commit, DiffBase, Failure, FileStatus, GraphRow, Kind, Op, RefLabel, Status, Why};
use crate::paths;
use crate::theme::{self, c, ca};
use crate::ui::{self, icon_button};

/// Commits read at a time; "Show older commits" reads this many more.
const HISTORY_PAGE: usize = 300;
const ROW_H: f32 = 26.;
const LANE_W: f32 = 12.;
/// Lanes drawn. Lanes past the last one share it (drawn faint), so every commit keeps its dot.
const MAX_LANES: usize = 10;
/// How a Commit & Push that committed and then couldn't push begins what it says.
const COMMITTED_NOT_PUSHED: &str = "Committed, but the push failed:";
const LANE_COLORS: [theme::Token; 8] = [theme::BLUE, theme::GREEN, theme::AMBER, theme::VIOLET, theme::CYAN, theme::PINK, theme::ORANGE, theme::RED];

pub enum GitPanelEvent {
    OpenDiff {
        root: PathBuf,
        file: FileStatus,
        base: DiffBase,
    },
    OpenFile(PathBuf),
    /// A file git couldn't merge (its path in the repository): show its conflicts.
    OpenConflict {
        root: PathBuf,
        file: String,
    },
    /// What a commit changed in one file.
    OpenCommitDiff {
        root: PathBuf,
        commit: Commit,
        file: FileStatus,
    },
    /// Number of changed files, or None outside a repository.
    Count(Option<usize>),
    /// The checked-out branch ("Detached at 1a2b3c4" when detached), or None outside a repository.
    Head(Option<String>),
    /// The list/tree choice changed (to save with the workspace).
    TreeView(bool),
    /// A block's History button: show this repository on its own, at its history.
    ShowAlone,
    /// The panel ran a git command that changed the repository: open diffs and conflicts read it
    /// again now, rather than when the watcher next gets to it.
    Changed,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Changes,
    History,
}

struct History {
    root: PathBuf,
    commits: Vec<Commit>,
    graph: Vec<GraphRow>,
    /// More commits may exist past the ones read.
    more: bool,
}

/// One row of the history list.
#[derive(Clone, Debug, PartialEq)]
enum HistoryRow {
    Commit(usize),
    /// A file changed by the open commit, shown as a list: (commit, file).
    File(usize, usize),
    /// A folder or file of the open commit's files, shown as a tree: (commit, row).
    Tree(usize, TreeItem),
    /// The open commit's files are being read.
    Loading(usize),
    More,
}

/// The rows under an open commit: its files as one list, or as a folder tree like Changes.
fn commit_file_rows(commit: usize, files: &[FileStatus], tree: bool, is_closed: &dyn Fn(&str) -> bool) -> Vec<HistoryRow> {
    if !tree {
        return (0..files.len()).map(|f| HistoryRow::File(commit, f)).collect();
    }
    file_tree(files, is_closed).into_iter().map(|item| HistoryRow::Tree(commit, item)).collect()
}

/// One row of the folder tree of changed files.
#[derive(Clone, Debug, PartialEq)]
enum TreeItem {
    Dir { path: String, label: String, depth: usize, open: bool },
    File { ix: usize, depth: usize },
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<usize>,
}

/// Changed files as a folder tree: folders before files, a folder that holds only one folder shown as
/// one row ("src/util"), and the contents of closed folders left out.
fn file_tree(files: &[FileStatus], is_closed: &dyn Fn(&str) -> bool) -> Vec<TreeItem> {
    let mut root = Node::default();
    for (ix, f) in files.iter().enumerate() {
        let mut node = &mut root;
        let mut parts: Vec<&str> = f.path.split('/').collect();
        parts.pop();
        for d in parts {
            node = node.dirs.entry(d.to_string()).or_default();
        }
        node.files.push(ix);
    }
    let mut out = vec![];
    emit_tree(&root, "", 0, is_closed, &mut out);
    out
}

fn emit_tree(node: &Node, prefix: &str, depth: usize, is_closed: &dyn Fn(&str) -> bool, out: &mut Vec<TreeItem>) {
    for (name, child) in &node.dirs {
        let (mut label, mut path, mut n) = (name.clone(), format!("{prefix}{name}"), child);
        while n.files.is_empty() && n.dirs.len() == 1 {
            let (sub, next) = n.dirs.iter().next().unwrap();
            label = format!("{label}/{sub}");
            path = format!("{path}/{sub}");
            n = next;
        }
        let open = !is_closed(&path);
        out.push(TreeItem::Dir { path: path.clone(), label, depth, open });
        if open {
            emit_tree(n, &format!("{path}/"), depth + 1, is_closed, out);
        }
    }
    out.extend(node.files.iter().map(|&ix| TreeItem::File { ix, depth }));
}

/// "now", "5m", "3h", "2d", "3w", "4mo", "2y".
fn short_age(then: i64, now: i64) -> String {
    let s = (now - then).max(0);
    let (m, h, d) = (s / 60, s / 3600, s / 86_400);
    match () {
        _ if m < 1 => "now".into(),
        _ if h < 1 => format!("{m}m"),
        _ if d < 1 => format!("{h}h"),
        _ if d < 14 => format!("{d}d"),
        _ if d < 60 => format!("{}w", d / 7),
        _ if d < 365 => format!("{}mo", d / 30),
        _ => format!("{}y", d / 365),
    }
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub struct GitPanel {
    root: Option<PathBuf>,
    status: Option<Status>,
    loaded: bool,
    seq: u64,
    tab: Tab,
    tree: bool,
    /// The panel is on screen (history is read only then).
    visible: bool,
    closed_dirs: HashSet<String>,
    /// The folder tree of the changed files, row by row. It is built when the status, the view or a
    /// folder changes, not for each frame: a frame builds only the rows on screen (see ui::Rows).
    /// Empty while Changes is a list, whose rows are the files.
    tree_rows: Vec<TreeItem>,
    /// The rows of Changes built for the last frame (for tests).
    drawn: std::ops::Range<usize>,
    message: Entity<TextareaState>,
    /// What is running: "Committing…", "Pushing…".
    busy: Option<&'static str>,
    /// The last commit, pull, push or stage that failed, and why.
    problem: Option<Failure>,
    /// git's own words for `problem` are shown under it.
    show_output: bool,
    /// The last commit or push that worked.
    done: Option<String>,
    /// The repository whose remote is being fetched, to count the commits to pull and to push.
    fetching: Option<PathBuf>,
    /// Why the last fetch asked for with Refresh failed, until the next fetch or change.
    fetch_failed: Option<String>,
    /// The repository and the branch it was last on. A rebase leaves its branch and comes back to
    /// it, which is not a switch.
    on_branch: Option<(PathBuf, String)>,
    history: Option<History>,
    history_seq: u64,
    history_limit: usize,
    history_loading: bool,
    /// The commit whose files are shown, and its files once read.
    open_commit: Option<(String, Option<Vec<FileStatus>>)>,
    /// Folders closed in the open commit's tree, apart from Changes' so closing one doesn't close the
    /// other. Each commit opens with every folder open.
    closed_commit_dirs: HashSet<String>,
    /// Drawn as one block of a workspace's Git panel, and whether its changes are folded away.
    block: bool,
    folded: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<GitPanelEvent> for GitPanel {}

fn code_color(code: Code) -> Hsla {
    match code {
        Code::Modified | Code::TypeChanged => c(theme::BLUE),
        Code::Added | Code::Untracked => c(theme::GREEN),
        Code::Deleted => c(theme::RED),
        Code::Renamed | Code::Copied => c(theme::VIOLET),
        // Not the accent: a project's own colour stands in for that, and may be any of the others.
        Code::Conflict => c(theme::ORANGE),
        Code::Unchanged => c(theme::MUTED),
    }
}

fn split_path(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((d, n)) => (d.to_string(), n.to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// The letter a changed file shows: what happened to it, the way the last commit would see it.
fn file_code(f: &FileStatus) -> Code {
    match f.kind {
        Kind::Conflict => Code::Conflict,
        Kind::Untracked => Code::Untracked,
        // A new, renamed or deleted file stays that, however it was edited after staging.
        Kind::Tracked if matches!(f.index, Code::Added | Code::Renamed | Code::Copied | Code::Deleted) => f.index,
        Kind::Tracked if f.worktree != Code::Unchanged => f.worktree,
        Kind::Tracked => f.index,
    }
}

/// Reverting deletes the file: it is in no commit (new, or added and never committed). A file in
/// conflict that a side added is in that side's commit.
fn is_new(f: &FileStatus, has_commits: bool) -> bool {
    !has_commits || f.kind == Kind::Untracked || (f.kind == Kind::Tracked && f.index == Code::Added)
}

/// What reverting a folder asks: the question, what will be lost (naming the files it deletes), and
/// the button that does it.
fn revert_folder_prompt(dir: &str, files: &[FileStatus], has_commits: bool) -> (String, String, &'static str) {
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let new: Vec<&str> = files.iter().filter(|f| is_new(f, has_commits)).map(|f| f.path.rsplit('/').next().unwrap_or(&f.path)).collect();
    let changed = files.len() - new.len();
    let mut detail = vec![];
    if changed > 0 {
        detail.push(format!("Changes to {changed} file{}, staged or not, will be lost: they will match the last commit again.", s(changed)));
    }
    if !new.is_empty() {
        let shown = new.iter().take(5).copied().collect::<Vec<_>>().join(", ");
        let more = if new.len() > 5 { format!(" and {} more", new.len() - 5) } else { String::new() };
        detail.push(format!("{} new file{} will be deleted, and can't be brought back: {shown}{more}.", new.len(), s(new.len())));
    }
    let button = if new.is_empty() { "Revert" } else { "Revert and delete" };
    (format!("Revert {} file{} in {dir}/?", files.len(), s(files.len())), detail.join("\n\n"), button)
}

/// Some of the file's changes are staged.
fn is_staged(f: &FileStatus) -> bool {
    f.kind == Kind::Tracked && f.index != Code::Unchanged
}

/// Some of the file's changes are not staged (a conflict counts: staging marks it resolved).
fn has_unstaged(f: &FileStatus) -> bool {
    f.kind != Kind::Tracked || f.worktree != Code::Unchanged
}

impl GitPanel {
    pub fn new(tree: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8).placeholder("Message (⌘↵ to commit)"));
        let subs = vec![cx.subscribe_in(&message, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { secondary: true, .. } => this.commit(false, window, cx),
            InputEvent::Change if this.problem.is_some() || this.done.is_some() => {
                this.problem = None;
                this.done = None;
                cx.notify();
            }
            _ => {}
        })];
        GitPanel {
            root: None,
            status: None,
            loaded: false,
            seq: 0,
            tab: Tab::Changes,
            tree,
            visible: false,
            closed_dirs: HashSet::new(),
            tree_rows: vec![],
            drawn: 0..0,
            message,
            busy: None,
            problem: None,
            show_output: false,
            done: None,
            fetching: None,
            fetch_failed: None,
            on_branch: None,
            history: None,
            history_seq: 0,
            history_limit: HISTORY_PAGE,
            history_loading: false,
            open_commit: None,
            closed_commit_dirs: HashSet::new(),
            block: false,
            folded: false,
            _subs: subs,
        }
    }

    pub fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    /// The checked-out branch as last read, or None outside a repository.
    pub fn head(&self) -> Option<String> {
        self.status.as_ref().map(head_label)
    }

    /// Draw as one block of a workspace's Git panel, or as a panel of its own. A block shows its
    /// changes; its history is shown with the panel on its own.
    pub fn set_block(&mut self, block: bool, cx: &mut Context<Self>) {
        if self.block != block {
            self.block = block;
            if block {
                self.tab = Tab::Changes;
            }
            cx.notify();
        }
    }

    pub fn is_folded(&self) -> bool {
        self.folded
    }

    pub fn toggle_fold(&mut self, cx: &mut Context<Self>) {
        self.folded = !self.folded;
        cx.notify();
    }

    /// Point the panel at a folder (the active terminal's project) and read its status.
    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.root.as_ref() != Some(&root) {
            self.root = Some(root);
            self.history = None;
            self.open_commit = None;
            self.history_limit = HISTORY_PAGE;
            self.refresh(cx);
        }
    }

    /// The panel was shown or hidden.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible && self.tab == Tab::History {
            self.load_history(cx);
        }
    }

    pub fn file_names(&self) -> Vec<String> {
        self.status.as_ref().map(|s| s.files.iter().map(|f| f.path.clone()).collect()).unwrap_or_default()
    }

    pub fn find(&self, path: &str) -> Option<(PathBuf, FileStatus)> {
        let s = self.status.as_ref()?;
        s.files.iter().find(|f| f.path == path).map(|f| (s.root.clone(), f.clone()))
    }

    /// Reads the status again, and the history too when it is on screen.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_with(true, cx);
    }

    /// Reads the status again; the history too when it is on screen and `history` (a file edit
    /// cannot change the history, a commit or a fetch can).
    pub fn refresh_with(&mut self, history: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.seq += 1;
        let seq = self.seq;
        let task = cx.background_spawn(async move { git::status(&root) });
        cx.spawn(async move |this, cx| {
            let status = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq {
                    return; // a newer refresh is on its way
                }
                this.loaded = true;
                cx.emit(GitPanelEvent::Count(status.as_ref().map(|s| s.files.len())));
                cx.emit(GitPanelEvent::Head(status.as_ref().map(head_label)));
                // Switched branches, here or in a terminal: the new branch's counts are as old as
                // its last fetch.
                let on = status.as_ref().and_then(|s| s.branch.clone().map(|b| (s.root.clone(), b)));
                let switched = matches!((&this.on_branch, &on), (Some(old), Some(new)) if old.0 == new.0 && old.1 != new.1);
                if on.is_some() {
                    this.on_branch = on;
                }
                // A failure that counted the conflicts left is out of date once one is resolved.
                let left = |s: &Option<Status>| s.as_ref().map_or(0, Status::conflicts);
                if left(&status) < left(&this.status) && this.problem.as_ref().is_some_and(|p| p.why == Why::Conflicts) {
                    this.problem = None;
                }
                // An edit to a file that had changes already leaves the list as it is.
                if this.status != status {
                    this.status = status;
                    this.build_tree();
                }
                if switched {
                    this.fetch(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        if history && self.visible && self.tab == Tab::History {
            self.load_history(cx);
        }
    }

    /// The Refresh button: reads the status, and fetches so the commits to pull and to push are
    /// counted against what the remote has now. Fetching only then and on a branch switch, never on
    /// a timer, keeps an idle Tern off the network.
    pub fn refresh_and_fetch(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.fetch(true, cx);
    }

    /// Fetches the checked-out branch's remote off the main thread, and reads the repository again
    /// if that moved anything. A branch without an upstream has no counts, so it isn't fetched. With
    /// `loud`, a fetch that fails says why (the Refresh button was pressed); otherwise the counts
    /// just stay as they were.
    fn fetch(&mut self, loud: bool, cx: &mut Context<Self>) {
        let on = self.status.as_ref().filter(|s| s.upstream.is_some() && !s.detached && Some(&s.root) == self.root.as_ref());
        let Some((root, branch)) = on.map(|s| (s.root.clone(), s.branch.clone())) else { return };
        if self.fetching.as_ref() == Some(&root) {
            return;
        }
        self.fetching = Some(root.clone());
        self.fetch_failed = None;
        cx.notify();
        let task = cx.background_spawn({
            let root = root.clone();
            async move { git::fetch(&root) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.fetching.as_ref() == Some(&root) {
                    this.fetching = None;
                }
                // The panel may show another folder by now.
                if this.root.as_ref() != Some(&root) {
                    return;
                }
                match result {
                    Ok(true) => this.refresh(cx),
                    Ok(false) => {}
                    Err(e) if loud => this.fetch_failed = Some(format!("Couldn't fetch, so the counts may be out of date:\n{e}")),
                    Err(_) => {}
                }
                // Switched meanwhile: the branch it is on now may follow another remote.
                if this.status.as_ref().is_some_and(|s| s.root == root && s.branch != branch) {
                    this.fetch(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The checked-out branch's remote is being fetched.
    fn is_fetching(&self) -> bool {
        self.fetching.is_some() && self.fetching.as_ref() == self.status.as_ref().map(|s| &s.root)
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == Tab::History {
            self.load_history(cx);
        }
        cx.notify();
    }

    /// Show changed files as a tree or a list, as another project's panel was just set to.
    pub fn follow_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        if self.tree != tree {
            self.tree = tree;
            self.build_tree();
            cx.notify();
        }
    }

    /// How many files have changes, once the status has been read.
    pub fn count(&self) -> Option<usize> {
        self.status.as_ref().map(|s| s.files.len())
    }

    fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.tree = tree;
        self.build_tree();
        cx.emit(GitPanelEvent::TreeView(tree));
        cx.notify();
    }

    fn toggle_dir(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.closed_dirs.remove(&path) {
            self.closed_dirs.insert(path);
        }
        self.build_tree();
        cx.notify();
    }

    /// Builds the folder tree's rows again: the status, the view or a folder changed.
    fn build_tree(&mut self) {
        self.tree_rows = match &self.status {
            Some(s) if self.tree => file_tree(&s.files, &|p| self.closed_dirs.contains(p)),
            _ => vec![],
        };
    }

    /// The changed files in a folder, as last read.
    fn files_in_dir(&self, dir: &str) -> Vec<FileStatus> {
        self.status.as_ref().map(|s| git::files_in(&s.files, dir).to_vec()).unwrap_or_default()
    }

    // ---------- staging, reverting, committing ----------

    /// Runs a git command that changes the repository, off the main thread, then reads the status
    /// again. `then` gets git's result.
    fn change<E: Into<Failure> + Send + 'static>(
        &mut self,
        busy: Option<&'static str>,
        op: impl FnOnce(&Path) -> Result<Option<String>, E> + Send + 'static,
        then: impl FnOnce(&mut Self, &Result<Option<String>, Failure>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.status.as_ref().map(|s| s.root.clone()) else { return };
        if self.busy.is_some() {
            return;
        }
        self.busy = busy;
        self.problem = None;
        self.show_output = false;
        self.done = None;
        self.fetch_failed = None;
        cx.notify();
        let task = cx.background_spawn(async move { op(&root).map_err(Into::into) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match &result {
                    Ok(done) => this.done = done.clone(),
                    Err(e) => this.problem = Some(e.clone()),
                }
                then(this, &result, window, cx);
                this.refresh(cx);
                cx.emit(GitPanelEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    fn stage(&mut self, files: Vec<FileStatus>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(None, move |root| git::stage(root, &files).map(|_| None), |_, _, _, _| {}, window, cx);
    }

    /// Stages a conflicted file, which tells git it is resolved. Asks first while it still has
    /// conflict markers in it: they would be committed as they are.
    fn mark_resolved(&mut self, file: FileStatus, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.status.as_ref().map(|s| s.root.clone()) else { return };
        if !matches!(conflict::read(&root, &file.path).state, conflict::State::Marked(_) | conflict::State::Unreadable(_)) {
            return self.stage(vec![file], window, cx);
        }
        let name = split_path(&file.path).1;
        let detail = "Staging it marks it as resolved, and the markers would be committed as they are.";
        let answer = window.prompt(PromptLevel::Warning, &format!("{name} still has conflict markers."), Some(detail), &["Stage anyway", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.stage(vec![file], window, cx));
            }
        })
        .detach();
    }

    /// Stages several files at once (a folder's, or all). Conflicted ones are left out: each is
    /// marked as resolved on its own, once it is.
    fn stage_many(&mut self, files: Vec<FileStatus>, window: &mut Window, cx: &mut Context<Self>) {
        let files: Vec<FileStatus> = files.into_iter().filter(|f| f.kind != Kind::Conflict).collect();
        if !files.is_empty() {
            self.stage(files, window, cx);
        }
    }

    fn unstage(&mut self, files: Vec<FileStatus>, window: &mut Window, cx: &mut Context<Self>) {
        self.change(None, move |root| git::unstage(root, &files).map(|_| None), |_, _, _, _| {}, window, cx);
    }

    fn stage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.status {
            Some(s) if s.conflicts() > 0 => self.stage_many(s.files.clone(), window, cx),
            _ => self.change(None, |root| git::stage_all(root).map(|_| None), |_, _, _, _| {}, window, cx),
        }
    }

    fn unstage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(None, |root| git::unstage_all(root).map(|_| None), |_, _, _, _| {}, window, cx);
    }

    /// Asks, then throws the file's changes away.
    fn confirm_discard(&mut self, file: FileStatus, window: &mut Window, cx: &mut Context<Self>) {
        let name = split_path(&file.path).1;
        let (message, detail, button) = if is_new(&file, true) {
            (format!("Delete {name}?"), "This new file is in no commit, so it can't be brought back.", "Delete file")
        } else {
            (format!("Revert {name}?"), "Its changes, staged or not, will be lost and it will match the last commit again.", "Revert")
        };
        let answer = window.prompt(PromptLevel::Warning, &message, Some(detail), &[button, "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.discard(file, window, cx));
            }
        })
        .detach();
    }

    fn discard(&mut self, file: FileStatus, window: &mut Window, cx: &mut Context<Self>) {
        let has_commits = self.status.as_ref().is_some_and(|s| s.commit.is_some());
        self.change(None, move |root| git::discard(root, &file, has_commits).map(|_| None), |_, _, _, _| {}, window, cx);
    }

    /// Asks, saying what will be lost and which new files deleted, then reverts every change in a folder.
    fn confirm_discard_dir(&mut self, dir: String, files: Vec<FileStatus>, window: &mut Window, cx: &mut Context<Self>) {
        let has_commits = self.status.as_ref().is_some_and(|s| s.commit.is_some());
        let (message, detail, button) = revert_folder_prompt(&dir, &files, has_commits);
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &[button, "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.discard_dir(dir, files, window, cx));
            }
        })
        .detach();
    }

    fn discard_dir(&mut self, dir: String, files: Vec<FileStatus>, window: &mut Window, cx: &mut Context<Self>) {
        let has_commits = self.status.as_ref().is_some_and(|s| s.commit.is_some());
        let n = files.len();
        self.change(
            Some("Reverting…"),
            move |root| {
                git::discard_many(root, &files, has_commits)?;
                Ok::<_, String>(Some(format!("Reverted {n} file{} in {dir}/.", if n == 1 { "" } else { "s" })))
            },
            |_, _, _, _| {},
            window,
            cx,
        );
    }

    /// Commits the staged changes, or every change when none are staged; then pushes, with `push`.
    fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.status else { return };
        if s.files.is_empty() {
            return;
        }
        // "Commit all" stages every change first: a conflicted file would go in with its markers.
        let conflicts = s.conflicts();
        if conflicts > 0 {
            let files = if conflicts == 1 { "1 file has".to_string() } else { format!("{conflicts} files have") };
            self.problem = Some(Failure { why: Why::Conflicts, text: format!("Can't commit yet: {files} conflicts left. Resolve them first."), output: None });
            self.done = None;
            cx.notify();
            return;
        }
        let message = self.message.read(cx).value().trim().to_string();
        if message.is_empty() {
            self.problem = Some("Write a commit message first.".into());
            self.message.update(cx, |m, cx| m.focus(window, cx));
            cx.notify();
            return;
        }
        let all = !s.files.iter().any(is_staged);
        self.change(
            Some(if push { "Committing and pushing…" } else { "Committing…" }),
            move |root| {
                let summary = git::commit(root, &message, all)?;
                if !push {
                    return Ok(Some(commit_note(&summary)));
                }
                match git::push(root) {
                    Ok(to) => Ok(Some(format!("Committed and pushed to {to}."))),
                    Err(e) => Err(Failure { text: format!("{COMMITTED_NOT_PUSHED}\n{}", e.text), ..e }),
                }
            },
            |this, result, window, cx| {
                // The commit is made even when only the push failed.
                if result.is_ok() || result.as_ref().is_err_and(|e| e.text.starts_with(COMMITTED_NOT_PUSHED)) {
                    this.message.update(cx, |m, cx| m.set_value("", window, cx));
                    if let Err(e) = result {
                        this.problem = Some(e.clone());
                    }
                }
            },
            window,
            cx,
        );
    }

    fn push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(Some("Pushing…"), |root| git::push(root).map(|to| Some(format!("Pushed to {to}."))), |_, _, _, _| {}, window, cx);
    }

    /// Pulls the branch from its upstream. A pull brings commits, so the history is read again too.
    fn pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(Some("Pulling…"), |root| git::pull(root).map(Some), |_, _, _, _| {}, window, cx);
    }

    // ---------- a merge or rebase that stopped ----------

    /// Opens the first conflicted file's conflicts.
    fn view_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.status else { return };
        if let Some(f) = s.files.iter().find(|f| f.kind == Kind::Conflict) {
            cx.emit(GitPanelEvent::OpenConflict { root: s.root.clone(), file: f.path.clone() });
        }
    }

    /// Goes on with the merge, rebase, cherry-pick or revert under way, once nothing is left to resolve.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(op) = self.status.as_ref().and_then(|s| s.stopped.as_ref()).map(|s| s.op()) else { return };
        let busy = match op {
            Op::Merge => "Finishing the merge…",
            Op::Rebase => "Continuing the rebase…",
            Op::CherryPick => "Continuing the cherry-pick…",
            Op::Revert => "Continuing the revert…",
        };
        self.change(Some(busy), move |root| git::go_on(root, op).map(Some), |_, _, _, _| {}, window, cx);
    }

    /// Asks, then gives up the merge or rebase under way.
    fn confirm_abort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(op) = self.status.as_ref().and_then(|s| s.stopped.as_ref()).map(|s| s.op()) else { return };
        let noun = op.noun();
        let detail = format!("Your branch and files go back to how they were before the {noun} began. What you resolved so far is lost.");
        let answer = window.prompt(PromptLevel::Warning, &format!("Abort the {noun}?"), Some(&detail), &[&format!("Abort {noun}"), "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.abort(window, cx));
            }
        })
        .detach();
    }

    fn abort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(op) = self.status.as_ref().and_then(|s| s.stopped.as_ref()).map(|s| s.op()) else { return };
        self.change(Some("Aborting…"), move |root| git::abort(root, op).map(Some), |_, _, _, _| {}, window, cx);
    }

    /// What is under way and what it waits for, over the changes: a merge, rebase, cherry-pick or
    /// revert that stopped, or files left in conflict by anything else (a stash). None when the
    /// repository is in neither state, which is nearly always.
    fn stopped_banner(&self, s: &Status, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conflicts = s.conflicts();
        if s.stopped.is_none() && conflicts == 0 {
            return None;
        }
        let files = if conflicts == 1 { "1 file has conflicts".to_string() } else { format!("{conflicts} files have conflicts") };
        let (headline, text) = match (&s.stopped, conflicts) {
            (Some(stopped), 0) => (stopped.headline(), format!("Nothing is left to resolve. {} to go on.", stopped.op().go_on())),
            (Some(stopped), _) => (stopped.headline(), format!("{files} (marked !). Open each one, choose what to keep, then stage it.")),
            (None, _) => (capitalized(&files), "Open each one (marked !), choose what to keep, then stage it.".to_string()),
        };
        let busy = self.busy.is_some();
        let button = |id: &'static str, label: String, primary: bool| {
            div()
                .id(id)
                .flex_none()
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .when(primary, |d| d.bg(c(theme::AMBER)).text_color(c(theme::ON_AMBER)).hover(|s| s.bg(c(theme::AMBER_HOVER))))
                .when(!primary, |d| {
                    d.border_1()
                        .border_color(c(theme::LINE_STRONG))
                        .bg(c(theme::RAISED))
                        .text_color(c(theme::TEXT))
                        .hover(|s| s.border_color(c(theme::BORDER_HOVER)))
                })
                .when(busy, |d| d.opacity(0.55).cursor_default())
                .child(label)
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .pt(px(2.))
            .when(conflicts > 0, |d| {
                d.child(button("git-view-conflicts", "View conflicts".into(), true).on_click(cx.listener(|this, _, _, cx| this.view_conflicts(cx))))
            })
            .when_some(s.stopped.as_ref().map(|st| st.op()), |d, op| {
                d.when(conflicts == 0, |d| {
                    d.child(button("git-go-on", op.go_on().into(), true).on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx))))
                })
                .child(button("git-abort", format!("Abort {}", op.noun()), false).on_click(cx.listener(|this, _, window, cx| this.confirm_abort(window, cx))))
            });
        Some(
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .p(px(10.))
                .border_b_1()
                .border_color(c(theme::LINE))
                .bg(ca(theme::ORANGE, 0.08))
                .child(div().pt(px(1.)).child(svg().path("icons/circle-alert.svg").size(px(14.)).flex_none().text_color(c(theme::ORANGE))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(c(theme::TEXT)).child(headline))
                        .child(div().text_color(c(theme::MUTED)).child(text))
                        .child(buttons),
                )
                .into_any_element(),
        )
    }

    // ---------- history ----------

    fn load_history(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.status.as_ref().map(|s| s.root.clone()).or_else(|| self.root.clone()) else { return };
        self.history_seq += 1;
        let (seq, limit) = (self.history_seq, self.history_limit);
        self.history_loading = true;
        let task = cx.background_spawn({
            let root = root.clone();
            async move {
                let commits = git::log(&root, limit);
                let graph = git::graph(&commits);
                (commits, graph)
            }
        });
        cx.spawn(async move |this, cx| {
            let (commits, graph) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.history_seq != seq {
                    return;
                }
                let more = commits.len() >= limit;
                if this.open_commit.as_ref().is_some_and(|(h, _)| !commits.iter().any(|c| c.hash == *h)) {
                    this.open_commit = None;
                }
                this.history = Some(History { root, commits, graph, more });
                this.history_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn show_more(&mut self, cx: &mut Context<Self>) {
        self.history_limit += HISTORY_PAGE;
        self.load_history(cx);
    }

    /// Shows or hides the files a commit changed.
    fn toggle_commit(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(h) = &self.history else { return };
        let Some(commit) = h.commits.get(ix).cloned() else { return };
        if self.open_commit.as_ref().is_some_and(|(hash, _)| *hash == commit.hash) {
            self.open_commit = None;
            cx.notify();
            return;
        }
        self.open_commit = Some((commit.hash.clone(), None));
        self.closed_commit_dirs.clear();
        cx.notify();
        let root = h.root.clone();
        let task = cx.background_spawn(async move { git::commit_files(&root, &commit) });
        cx.spawn(async move |this, cx| {
            let files = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((hash, slot)) = this.open_commit.as_mut()
                    && this.history.as_ref().and_then(|h| h.commits.get(ix)).is_some_and(|c| c.hash == *hash)
                {
                    *slot = Some(files);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_commit_dir(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.closed_commit_dirs.remove(&path) {
            self.closed_commit_dirs.insert(path);
        }
        cx.notify();
    }

    fn history_rows(&self) -> Vec<HistoryRow> {
        let Some(h) = &self.history else { return vec![] };
        let mut rows = Vec::with_capacity(h.commits.len() + 1);
        let closed = |p: &str| self.closed_commit_dirs.contains(p);
        for (i, commit) in h.commits.iter().enumerate() {
            rows.push(HistoryRow::Commit(i));
            if let Some((hash, files)) = &self.open_commit
                && *hash == commit.hash
            {
                match files {
                    None => rows.push(HistoryRow::Loading(i)),
                    Some(files) => rows.extend(commit_file_rows(i, files, self.tree, &closed)),
                }
            }
        }
        if h.more {
            rows.push(HistoryRow::More);
        }
        rows
    }

    fn render_history_rows(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.history_rows();
        let Some(h) = &self.history else { return vec![] };
        let now = now_secs();
        range
            .filter_map(|r| {
                Some(match rows.get(r)?.clone() {
                    HistoryRow::Commit(i) => {
                        let commit = &h.commits[i];
                        let open = self.open_commit.as_ref().is_some_and(|(hash, _)| *hash == commit.hash);
                        let short = &commit.hash[..commit.hash.len().min(7)];
                        let tip = format!(
                            "{}\n{} · {} · {}",
                            commit.subject,
                            commit.author,
                            crate::store::time_ago(commit.time as u64 * 1000, now as u64 * 1000),
                            short
                        );
                        div()
                            .id(("hist", r))
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .pr(px(10.))
                            .when(open, |d| d.bg(c(theme::RAISED)))
                            .when(!open, |d| d.hover(|s| s.bg(c(theme::HOVER))))
                            .tooltip(ui::tooltip(tip))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_commit(i, cx)))
                            .child(graph_cell(Some(&h.graph[i]), commit.is_head))
                            .child(
                                div().flex_1().min_w_0().flex().items_center().gap(px(5.)).children(commit.refs.iter().map(ref_pill)).child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(if commit.is_head { c(theme::TEXT) } else { c(theme::TEXT_SOFT) })
                                        .when(commit.is_head, |d| d.font_weight(FontWeight::MEDIUM))
                                        .child(commit.subject.clone()),
                                ),
                            )
                            .child(div().flex_none().pl(px(8.)).text_size(px(11.)).text_color(c(theme::FAINT)).child(short_age(commit.time, now)))
                            .into_any_element()
                    }
                    HistoryRow::File(i, f) => self.commit_file_row(r, i, f, None, cx)?,
                    HistoryRow::Tree(i, TreeItem::File { ix, depth }) => self.commit_file_row(r, i, ix, Some(depth), cx)?,
                    HistoryRow::Tree(i, TreeItem::Dir { path, label, depth, open }) => div()
                        .id(("hist-dir", r))
                        .h(px(ROW_H))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .pr(px(10.))
                        .bg(ca(theme::RAISED, 0.5))
                        .hover(|s| s.bg(c(theme::HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_commit_dir(path.clone(), cx)))
                        .child(graph_cell(None, false).below(&h.graph.get(i)?.below).pad(18. + 14. * depth as f32))
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .text_color(c(theme::FAINT))
                                .child(ui::icon(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }, 12.)),
                        )
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(c(theme::TEXT_SOFT)).child(label))
                        .into_any_element(),
                    HistoryRow::Loading(i) => div()
                        .h(px(ROW_H))
                        .flex()
                        .items_center()
                        .child(graph_cell(None, false).below(&h.graph[i].below).pad(18.))
                        .child(div().text_size(px(12.)).text_color(c(theme::FAINT)).child("Reading changed files…"))
                        .into_any_element(),
                    HistoryRow::More => div()
                        .id("hist-more")
                        .h(px(ROW_H))
                        .flex()
                        .items_center()
                        .px(px(13.))
                        .text_size(px(12.))
                        .text_color(c(theme::BLUE))
                        .hover(|s| s.text_color(c(theme::TEXT)))
                        .on_click(cx.listener(|this, _, _, cx| this.show_more(cx)))
                        .child("Show older commits")
                        .into_any_element(),
                })
            })
            .collect()
    }

    /// A file the open commit changed (the `f`th); a click shows what the commit changed in it. In the
    /// tree (`depth`), it lines up with the folders beside it and its folder isn't repeated.
    fn commit_file_row(&self, r: usize, i: usize, f: usize, depth: Option<usize>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (Some(h), Some((_, Some(files)))) = (&self.history, &self.open_commit) else { return None };
        let file = files.get(f)?.clone();
        let (dir, name) = split_path(&file.path);
        let code = file.index;
        let (root, commit) = (h.root.clone(), h.commits.get(i)?.clone());
        let tip = match &file.orig_path {
            Some(orig) => format!("{}: {} → {}", code.describe(), orig, file.path),
            None => format!("{}: {}", code.describe(), file.path),
        };
        Some(
            div()
                .id(("hist-file", r))
                .h(px(ROW_H))
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .pr(px(10.))
                .bg(ca(theme::RAISED, 0.5))
                .hover(|s| s.bg(c(theme::HOVER)))
                .tooltip(ui::tooltip(tip))
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(GitPanelEvent::OpenCommitDiff { root: root.clone(), commit: commit.clone(), file: file.clone() })),
                )
                // A folder's name starts 20 past its indent (chevron and gap), a file's letter 8 past (the
                // gap): 12 more lines a file up with the folders beside it.
                .child(graph_cell(None, false).below(&h.graph.get(i)?.below).pad(depth.map_or(18., |d| 30. + 14. * d as f32)))
                .child(
                    div()
                        .w(px(10.))
                        .flex_none()
                        .font_family("Menlo")
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(code_color(code))
                        .child(code.letter()),
                )
                .child(div().flex_none().max_w(relative(0.6)).truncate().text_size(px(12.5)).child(name))
                .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(c(theme::FAINT)).when(depth.is_none(), |d| d.child(dir)))
                .into_any_element(),
        )
    }

    // ---------- changes ----------

    fn row(&self, ix: usize, f: &FileStatus, root: &Path, depth: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let code = file_code(f);
        let (staged, unstaged) = (is_staged(f), has_unstaged(f));
        let (dir, name) = split_path(&f.path);
        let mut tip = match &f.orig_path {
            Some(orig) => format!("{}: {} → {}", code.describe(), orig, f.path),
            None => format!("{}: {}", code.describe(), f.path),
        };
        if let Some(kind) = conflict::Kind::of(f) {
            let stopped = self.status.as_ref().and_then(|s| s.stopped.as_ref());
            tip.push_str(&format!("\n{}. Click to resolve it.", kind.describe(stopped)));
        }
        match (staged, unstaged) {
            (true, false) => tip.push_str("\nStaged for the next commit"),
            (true, true) => tip.push_str("\nPartly staged: some changes are not staged yet"),
            _ => {}
        }
        let group: SharedString = format!("git-row-{ix}").into();
        let file = f.clone();
        let root = root.to_path_buf();
        let open = {
            let file = file.clone();
            move |_: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| match file.kind {
                Kind::Tracked => cx.emit(GitPanelEvent::OpenDiff { root: root.clone(), file: file.clone(), base: DiffBase::All }),
                Kind::Conflict => cx.emit(GitPanelEvent::OpenConflict { root: root.clone(), file: file.path.clone() }),
                Kind::Untracked => cx.emit(GitPanelEvent::OpenFile(root.join(&file.path))),
            }
        };
        let action = |id: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id((id, ix))
                .size(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .text_color(c(theme::MUTED))
                .hover(|s| s.bg(c(theme::LINE_STRONG)).text_color(c(theme::TEXT)))
                .child(svg().path(icon).size(px(14.)).text_color(c(theme::MUTED)))
                .tooltip(ui::tooltip(label))
        };
        let revert_label = if is_new(&file, true) { "Delete this new file" } else { "Revert changes" };
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .child(action("git-revert", "icons/undo-2.svg", revert_label).on_click(cx.listener({
                let file = file.clone();
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.confirm_discard(file.clone(), window, cx);
                }
            })))
            .when(staged, |d| {
                let file = file.clone();
                d.child(action("git-unstage", "icons/minus.svg", "Unstage").on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.unstage(vec![file.clone()], window, cx);
                })))
            })
            .when(unstaged, |d| {
                let file = file.clone();
                let label = if file.kind == Kind::Conflict { "Stage (mark as resolved)" } else { "Stage" };
                d.child(action("git-stage", "icons/plus.svg", label).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match file.kind {
                        Kind::Conflict => this.mark_resolved(file.clone(), window, cx),
                        _ => this.stage(vec![file.clone()], window, cx),
                    }
                })))
            });
        div()
            .id(("git-row", ix))
            .group(group.clone())
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(9.))
            .pl(px(13. + depth.map_or(0., |d| 14. * d as f32 + 18.)))
            .pr(px(6.))
            .hover(|s| s.bg(c(theme::HOVER)))
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(open))
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .font_family("Menlo")
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(code_color(code))
                    .child(code.letter()),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.7))
                    .truncate()
                    .when(code == Code::Deleted, |d| d.line_through().text_color(c(theme::MUTED)))
                    .when(code == Code::Conflict, |d| d.text_color(code_color(code)))
                    .child(name),
            )
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(c(theme::FAINT)).when(depth.is_none(), |d| d.child(dir)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .min_w(px(22.))
                    .child(actions)
                    // Staged files keep a check; hovering swaps it for the buttons.
                    .when(staged, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(4.))
                                .group_hover(group.clone(), |s| s.invisible())
                                .text_color(if unstaged { c(theme::FAINT) } else { c(theme::GREEN) })
                                .child(svg().path("icons/check.svg").size(px(13.)).text_color(if unstaged { c(theme::FAINT) } else { c(theme::GREEN) })),
                        )
                    }),
            )
            .into_any_element()
    }

    // One row's worth of values, used once: a struct for them would only be passed straight through.
    #[allow(clippy::too_many_arguments)]
    fn dir_row(&self, ix: usize, path: &str, label: &str, depth: usize, open: bool, unstaged: bool, cx: &mut Context<Self>) -> AnyElement {
        let path = path.to_string();
        let group: SharedString = format!("git-dir-{ix}").into();
        let hover_button = |id: &'static str, icon: &'static str, tip: &'static str| {
            div()
                .id((id, ix))
                .size(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .hover(|s| s.bg(c(theme::LINE_STRONG)))
                .child(svg().path(icon).size(px(14.)).text_color(c(theme::MUTED)))
                .tooltip(ui::tooltip(tip))
        };
        // A folder's files are looked up when a button is clicked: a row is built for every frame.
        let revert = {
            let dir = path.clone();
            hover_button("git-dir-revert", "icons/undo-2.svg", "Revert everything in this folder").on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.confirm_discard_dir(dir.clone(), this.files_in_dir(&dir), window, cx)
            }))
        };
        let dir = path.clone();
        div()
            .id(("git-dir", ix))
            .group(group.clone())
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(13. + 14. * depth as f32))
            .pr(px(6.))
            .hover(|s| s.bg(c(theme::HOVER)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_dir(path.clone(), cx)))
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .text_color(c(theme::FAINT))
                    .child(ui::icon(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }, 12.)),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(c(theme::TEXT_SOFT)).child(label.to_string()))
            .child(revert)
            .child(
                hover_button(
                    "git-dir-stage",
                    if unstaged { "icons/plus.svg" } else { "icons/minus.svg" },
                    if unstaged { "Stage everything in this folder" } else { "Unstage everything in this folder" },
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let files = this.files_in_dir(&dir);
                    if unstaged { this.stage_many(files, window, cx) } else { this.unstage(files, window, cx) }
                })),
            )
            .into_any_element()
    }

    /// The changed files, as a list or a tree. Only the rows on screen are built, however many
    /// files changed.
    fn file_rows(&self, cx: &mut Context<Self>) -> ui::Rows {
        let count = if self.tree { self.tree_rows.len() } else { self.count().unwrap_or(0) };
        ui::rows("git-changes", count, ROW_H, cx.processor(Self::render_file_rows))
    }

    fn render_file_rows(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.drawn = range.clone();
        let Some(s) = &self.status else { return vec![] };
        range
            .filter_map(|r| {
                if !self.tree {
                    return Some(self.row(r, s.files.get(r)?, &s.root, None, cx));
                }
                Some(match self.tree_rows.get(r)? {
                    TreeItem::Dir { path, label, depth, open } => {
                        // Conflicts are left out of a folder's staging: each is marked as resolved on its own.
                        let unstaged = git::files_in(&s.files, path).iter().any(|f| f.kind != Kind::Conflict && has_unstaged(f));
                        self.dir_row(r, path, label, *depth, *open, unstaged, cx)
                    }
                    TreeItem::File { ix, depth } => self.row(r, s.files.get(*ix)?, &s.root, Some(*depth), cx),
                })
            })
            .collect()
    }

    /// "Changes", how many and how many staged, with Stage all and Unstage all; None with no changes.
    fn changes_header(&self, files: &[FileStatus], cx: &mut Context<Self>) -> Option<AnyElement> {
        if files.is_empty() {
            return None;
        }
        let staged = files.iter().filter(|f| is_staged(f)).count();
        let unstaged = files.iter().any(|f| f.kind != Kind::Conflict && has_unstaged(f));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .pl(px(13.))
                .pr(px(6.))
                .text_size(px(12.))
                .text_color(c(theme::MUTED))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Changes"))
                .child(div().flex_1().text_color(c(theme::FAINT)).child(if staged > 0 {
                    format!("{} · {staged} staged", files.len())
                } else {
                    files.len().to_string()
                }))
                .when(staged > 0, |d| {
                    d.child(
                        icon_button("git-unstage-all", "icons/minus.svg", "Unstage all")
                            .on_click(cx.listener(|this, _, window, cx| this.unstage_all(window, cx))),
                    )
                })
                .when(unstaged, |d| {
                    d.child(icon_button("git-stage-all", "icons/plus.svg", "Stage all").on_click(cx.listener(|this, _, window, cx| this.stage_all(window, cx))))
                })
                .into_any_element(),
        )
    }

    /// One repository of a workspace's Git panel: a row with its name, branch, pull and push, then
    /// (unless folded) its commit box and changes. The panel around the blocks scrolls.
    fn render_block(&self, cx: &mut Context<Self>) -> AnyElement {
        let home = paths::home();
        let name = self.root.as_ref().map(|r| paths::file_name(r)).unwrap_or_default();
        let tip = self.root.as_ref().map(|r| paths::tildify(r, &home)).unwrap_or_default();
        let folded = self.folded;
        let count = self.status.as_ref().map(|s| s.files.len()).filter(|n| *n > 0);
        let head = self.status.as_ref().map(|s| {
            let label = head_label(s);
            // The branch keeps its width (a long one is cut); the repository's name gives way first.
            div()
                .id("git-block-branch")
                .flex()
                .flex_none()
                .max_w(px(110.))
                .items_center()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(c(theme::MUTED))
                .tooltip(ui::tooltip(label.clone()))
                .child(ui::icon("icons/git-branch.svg", 12.).flex_none().text_color(c(theme::AMBER)))
                .child(div().min_w_0().truncate().child(label))
        });
        let toggle = div()
            .id("git-block-toggle")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .tooltip(ui::tooltip(tip))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_fold(cx)))
            .child(
                div().flex_none().text_color(c(theme::FAINT)).child(ui::icon(if folded { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" }, 12.)),
            )
            .child(div().min_w(px(40.)).flex_shrink(1.).truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT)).child(name))
            .children(head);
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(36.))
            .pl(px(8.))
            .pr(px(6.))
            .hover(|s| s.bg(c(theme::HOVER)))
            .child(toggle)
            .children(self.status.as_ref().and_then(|s| self.sync_buttons(s, cx)))
            // Folded, its changes are still counted.
            .when_some(count.filter(|_| folded), |d, n| {
                d.child(div().flex_none().px(px(4.)).text_size(px(11.5)).text_color(c(theme::FAINT)).child(n.to_string()))
            })
            .when(self.status.is_some(), |d| {
                d.child(icon_button("git-block-history", "icons/clock.svg", "History").on_click(cx.listener(|_, _, _, cx| cx.emit(GitPanelEvent::ShowAlone))))
            })
            .child(
                icon_button("git-block-refresh", "icons/refresh-cw.svg", "Fetch and refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_and_fetch(cx))),
            );
        let quiet = |text: &'static str| div().pl(px(26.)).pb(px(10.)).text_size(px(12.)).text_color(c(theme::FAINT)).child(text).into_any_element();
        let banner = self.status.as_ref().and_then(|s| self.stopped_banner(s, cx));
        let body: Option<AnyElement> = match &self.status {
            // Folded, how its last pull or push went still shows, and a merge that waits.
            _ if folded => {
                let line = self.status_line(cx).map(|line| line.pl(px(26.)).pr(px(10.)).pb(px(10.)));
                (banner.is_some() || line.is_some()).then(|| div().flex().flex_col().children(banner).children(line).into_any_element())
            }
            None if !self.loaded => Some(quiet("Reading git status…")),
            None => Some(quiet("Not in a git repository.")),
            Some(s) => Some(match self.commit_box(s, cx) {
                // Nothing to commit or push.
                None if s.files.is_empty() && banner.is_none() => quiet("No changes."),
                commit => div()
                    .flex()
                    .flex_col()
                    .pb(px(6.))
                    .children(banner)
                    .children(commit)
                    .children(self.changes_header(&s.files, cx))
                    .child(self.file_rows(cx))
                    .into_any_element(),
            }),
        };
        div().flex().flex_col().flex_none().border_b_1().border_color(c(theme::LINE)).child(row).children(body).into_any_element()
    }

    /// ↓ Pull and ↑ Push beside the branch, with the commits to pull and to push as of the last fetch.
    /// A branch with no upstream gets only ↑, which publishes it; a detached HEAD gets neither.
    fn sync_buttons(&self, s: &Status, cx: &mut Context<Self>) -> Option<AnyElement> {
        if s.branch.is_none() || s.detached {
            return None;
        }
        let busy = self.busy.is_some();
        // Dimmed while a fetch checks the counts; a click meanwhile waits for it (see git::RemoteTurn).
        let fetching = self.is_fetching() && !busy;
        let commits = |n: u32| format!("{n} commit{}", if n == 1 { "" } else { "s" });
        let button = |id: &'static str, icon: &'static str, count: Option<u32>, tip: String| {
            let lit = count.is_some_and(|n| n > 0);
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.))
                .h(px(22.))
                .px(px(5.))
                .rounded(px(5.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if lit { c(theme::TEXT) } else { c(theme::FAINT) })
                .when(!busy, |d| d.hover(|s| s.bg(c(theme::HOVER)).text_color(c(theme::TEXT))))
                .when(busy, |d| d.opacity(0.55).cursor_default())
                .when(fetching, |d| d.opacity(0.55))
                .tooltip(ui::tooltip(tip))
                .child(svg().path(icon).size(px(13.)).text_color(if lit { c(theme::AMBER) } else { c(theme::MUTED) }))
                .when_some(count, |d, n| d.child(n.to_string()))
        };
        let push = match &s.upstream {
            Some(up) if s.ahead > 0 => format!("Push {} to {up}", commits(s.ahead)),
            Some(up) => format!("Push to {up}: nothing to push"),
            None => "Publish this branch: push it and track it".to_string(),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(1.))
                .when_some(s.upstream.clone(), |d, up| {
                    let tip = if s.behind > 0 { format!("Pull {} from {up} (as of the last fetch)", commits(s.behind)) } else { format!("Pull from {up}") };
                    d.child(button("git-pull", "icons/arrow-down.svg", Some(s.behind), tip).on_click(cx.listener(|this, _, window, cx| this.pull(window, cx))))
                })
                .child(
                    button("git-push-head", "icons/arrow-up.svg", s.upstream.as_ref().map(|_| s.ahead), push)
                        .on_click(cx.listener(|this, _, window, cx| this.push(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// The message box and the Commit, Commit & Push (or Push) buttons.
    fn commit_box(&self, s: &Status, cx: &mut Context<Self>) -> Option<AnyElement> {
        let changes = !s.files.is_empty();
        if !changes && s.ahead == 0 && self.busy.is_none() && self.problem.is_none() && self.done.is_none() && self.fetch_failed.is_none() {
            return None;
        }
        let staged = s.files.iter().filter(|f| is_staged(f)).count();
        let busy = self.busy;
        let button = |id: &'static str, icon: &'static str, label: String, primary: bool, tip: String| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .px(px(8.))
                .rounded(px(6.))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .when(primary, |d| d.bg(c(theme::AMBER)).text_color(c(theme::ON_AMBER)).hover(|s| s.bg(c(theme::AMBER_HOVER))))
                .when(!primary, |d| {
                    d.border_1()
                        .border_color(c(theme::LINE_STRONG))
                        .bg(c(theme::RAISED))
                        .text_color(c(theme::TEXT))
                        .hover(|s| s.border_color(c(theme::BORDER_HOVER)))
                })
                .when(busy.is_some(), |d| d.opacity(0.55).cursor_default())
                .tooltip(ui::tooltip(tip))
                .child(svg().path(icon).size(px(14.)).text_color(if primary { c(theme::ON_AMBER) } else { c(theme::MUTED) }))
                .child(div().truncate().child(label))
        };
        let buttons = if changes {
            let (label, tip) = if staged > 0 {
                ("Commit".to_string(), format!("Commit the {staged} staged file{} (⌘↵)", if staged == 1 { "" } else { "s" }))
            } else {
                ("Commit all".to_string(), "Nothing is staged: stage every change and commit it (⌘↵)".to_string())
            };
            div()
                .flex()
                .gap(px(6.))
                .child(button("git-commit", "icons/check.svg", label, true, tip).on_click(cx.listener(|this, _, window, cx| this.commit(false, window, cx))))
                .child(
                    button("git-commit-push", "icons/cloud-upload.svg", "Commit & Push".into(), false, "Commit, then push the branch".into())
                        .on_click(cx.listener(|this, _, window, cx| this.commit(true, window, cx))),
                )
                .into_any_element()
        } else if s.ahead > 0 {
            let n = s.ahead;
            button("git-push", "icons/cloud-upload.svg", format!("Push {n} commit{}", if n == 1 { "" } else { "s" }), true, "Push the branch".into())
                .on_click(cx.listener(|this, _, window, cx| this.push(window, cx)))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(8.))
                .p(px(10.))
                .border_b_1()
                .border_color(c(theme::LINE))
                .when(changes, |d| d.child(Textarea::new(&self.message).text_size(px(12.5))))
                .child(buttons)
                .children(self.status_line(cx))
                .into_any_element(),
        )
    }

    /// What is running, or how the last commit, pull, push or fetch went. It is the commit box's
    /// last line; the History tab and a folded block have no commit box and show it on its own, so
    /// a pull, push or Refresh there never fails without a word.
    ///
    /// A failure comes with its next step when Tern can take it (a rejected push: Pull), and with
    /// git's own words to unfold when the line above them is Tern's.
    fn status_line(&self, cx: &mut Context<Self>) -> Option<Div> {
        let line = |text: String, color: theme::Token| div().text_size(px(12.)).text_color(c(color)).child(text);
        let problem = match (self.busy, &self.problem, &self.fetch_failed, &self.done) {
            (Some(b), ..) => return Some(line(b.to_string(), theme::MUTED)),
            (_, Some(problem), ..) => problem,
            (_, _, Some(e), _) => return Some(line(e.clone(), theme::RED)),
            (_, _, _, Some(d)) => return Some(line(d.clone(), theme::GREEN)),
            _ => return None,
        };
        // Something to act on is a warning; the remote or git itself failing is an error.
        let color = match problem.why {
            Why::SignIn | Why::Offline | Why::Other => theme::RED,
            _ => theme::ORANGE,
        };
        let link = |id: &'static str, label: &'static str| {
            div().id(id).flex_none().text_size(px(12.)).text_color(c(theme::BLUE)).hover(|s| s.text_color(c(theme::TEXT))).child(label)
        };
        let shown = self.show_output;
        let next = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .when(problem.why == Why::RemoteAhead, |d| {
                d.child(link("git-problem-pull", "Pull now").on_click(cx.listener(|this, _, window, cx| this.pull(window, cx))))
            })
            .when(problem.output.is_some(), |d| {
                d.child(link("git-problem-output", if shown { "Hide git's output" } else { "Show git's output" }).on_click(cx.listener(|this, _, _, cx| {
                    this.show_output = !this.show_output;
                    cx.notify();
                })))
            });
        let output = problem.output.clone().filter(|_| shown).map(|text| {
            div()
                .p(px(8.))
                .rounded(px(6.))
                .bg(c(theme::RAISED))
                .font_family("Menlo")
                .text_size(px(11.))
                .text_color(c(theme::TEXT_SOFT))
                .children(text.lines().map(|l| div().child(l.to_string())))
        });
        let has_next = problem.why == Why::RemoteAhead || problem.output.is_some();
        Some(div().flex().flex_col().gap(px(6.)).child(line(problem.text.clone(), color)).children(has_next.then_some(next)).children(output))
    }

    // ---------- tests ----------

    /// What the panel lists, one string per row (for tests).
    pub fn test_rows(&self) -> Vec<String> {
        if self.tab == Tab::History {
            let Some(h) = &self.history else { return vec![] };
            return self
                .history_rows()
                .into_iter()
                .map(|r| match r {
                    HistoryRow::Commit(i) => {
                        let c = &h.commits[i];
                        let refs: Vec<String> = c
                            .refs
                            .iter()
                            .map(|r| match r {
                                RefLabel::Branch { name, head: true } => format!("{name}*"),
                                RefLabel::Branch { name, .. } | RefLabel::Remote(name) => name.clone(),
                                RefLabel::Tag(t) => format!("tag {t}"),
                            })
                            .collect();
                        format!(
                            "{}{} {}{}",
                            h.graph[i].col,
                            if c.is_head { "@" } else { "*" },
                            c.subject,
                            if refs.is_empty() { String::new() } else { format!(" [{}]", refs.join(", ")) }
                        )
                    }
                    HistoryRow::File(_, f) => match &self.open_commit {
                        Some((_, Some(files))) => format!("    {} {}", files[f].index.letter(), files[f].path),
                        _ => String::new(),
                    },
                    HistoryRow::Tree(_, TreeItem::Dir { label, depth, .. }) => format!("    {}{label}/", "  ".repeat(depth)),
                    HistoryRow::Tree(_, TreeItem::File { ix, depth }) => match &self.open_commit {
                        Some((_, Some(files))) => format!("    {}{} {}", "  ".repeat(depth), files[ix].index.letter(), split_path(&files[ix].path).1),
                        _ => String::new(),
                    },
                    HistoryRow::Loading(_) => "    …".into(),
                    HistoryRow::More => "more".into(),
                })
                .collect();
        }
        let Some(s) = &self.status else { return vec![] };
        let files = &s.files;
        let mark = |f: &FileStatus| match (is_staged(f), has_unstaged(f)) {
            (true, false) => " (staged)",
            (true, true) => " (partly staged)",
            _ => "",
        };
        if !self.tree {
            return files.iter().map(|f| format!("{}{}", f.path, mark(f))).collect();
        }
        self.tree_rows
            .iter()
            .filter_map(|item| {
                Some(match item {
                    TreeItem::Dir { label, depth, .. } => format!("{}{label}/", "  ".repeat(*depth)),
                    TreeItem::File { ix, depth } => {
                        let f = files.get(*ix)?;
                        format!("{}{}{}", "  ".repeat(*depth), split_path(&f.path).1, mark(f))
                    }
                })
            })
            .collect()
    }

    /// The commit box's state (for tests).
    pub fn test_info(&self, cx: &App) -> serde_json::Value {
        let s = self.status.as_ref();
        let why = self.problem.as_ref().map(|p| match p.why {
            Why::Conflicts => "conflicts",
            Why::Unfinished => "unfinished",
            Why::RemoteAhead => "remoteAhead",
            Why::Diverged => "diverged",
            Why::LocalChanges => "localChanges",
            Why::SignIn => "signIn",
            Why::Offline => "offline",
            Why::Other => "other",
        });
        serde_json::json!({
            "message": self.message.read(cx).value().to_string(), "busy": self.busy,
            "error": self.problem.as_ref().map(|p| &p.text).or(self.fetch_failed.as_ref()),
            "why": why, "output": self.problem.as_ref().and_then(|p| p.output.clone()), "outputShown": self.show_output,
            "done": self.done, "fetching": self.is_fetching(),
            "upstream": s.and_then(|s| s.upstream.clone()), "ahead": s.map(|s| s.ahead), "behind": s.map(|s| s.behind),
            // The rows of Changes built for the last frame: [first, one past the last].
            "drawn": [self.drawn.start, self.drawn.end],
            "conflicts": s.map(|s| s.conflicts()), "stopped": s.and_then(|s| s.stopped.as_ref()).map(|st| st.headline()),
            "goOn": s.and_then(|s| s.stopped.as_ref()).filter(|_| s.is_some_and(|s| s.conflicts() == 0)).map(|st| st.op().go_on()),
        })
    }

    /// Test hooks: "tab" ("changes"/"history"), "tree" (true/false), "dir" (folder path), "commit"
    /// (row index of a commit), "commit_file" (file index of the open commit), "commit_dir" (folder path
    /// in the open commit's tree), "more"; changes:
    /// "stage", "unstage", "discard" (a path; discarding does not ask), "stage_all", "unstage_all",
    /// "message" (text), "commit_changes" (true to push too), "push", "pull", "refresh" (as the Refresh
    /// button: fetch too); a merge or rebase that stopped: "view_conflicts", "go_on", "abort" (aborting
    /// does not ask), "stage_dir" (a folder of the tree, as its + button), "output" (show or hide
    /// git's own words for the last failure). "stage" on a conflicted file does not ask either.
    pub fn test_op(&mut self, op: &str, arg: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let file = || self.status.as_ref().and_then(|s| s.files.iter().find(|f| Some(f.path.as_str()) == arg.as_str()).cloned());
        match op {
            "tab" => self.set_tab(if arg == "history" { Tab::History } else { Tab::Changes }, cx),
            "tree" => self.set_tree(arg.as_bool().unwrap_or(true), cx),
            "dir" => self.toggle_dir(arg.as_str().unwrap_or("").to_string(), cx),
            "stage" => file().into_iter().for_each(|f| self.stage(vec![f], window, cx)),
            "unstage" => file().into_iter().for_each(|f| self.unstage(vec![f], window, cx)),
            "discard" => file().into_iter().for_each(|f| self.discard(f, window, cx)),
            // A folder of the tree, as its revert button does once you confirm.
            "discard_dir" => {
                let dir = arg.as_str().unwrap_or("").trim_end_matches('/').to_string();
                let files = self.files_in_dir(&dir);
                self.discard_dir(dir, files, window, cx);
            }
            "pull" => self.pull(window, cx),
            "view_conflicts" => self.view_conflicts(cx),
            "go_on" => self.go_on(window, cx),
            "abort" => self.abort(window, cx),
            "stage_dir" => {
                let prefix = format!("{}/", arg.as_str().unwrap_or("").trim_end_matches('/'));
                let files = self.status.as_ref().map(|s| s.files.iter().filter(|f| f.path.starts_with(&prefix)).cloned().collect()).unwrap_or_default();
                self.stage_many(files, window, cx);
            }
            "output" => {
                self.show_output = !self.show_output;
                cx.notify();
            }
            "refresh" => self.refresh_and_fetch(cx),
            "stage_all" => self.stage_all(window, cx),
            "unstage_all" => self.unstage_all(window, cx),
            "message" => {
                let text = arg.as_str().unwrap_or("").to_string();
                self.message.update(cx, |m, cx| m.set_value(text, window, cx));
            }
            "commit_changes" => self.commit(arg.as_bool().unwrap_or(false), window, cx),
            "push" => self.push(window, cx),
            "commit" => self.toggle_commit(arg.as_u64().unwrap_or(0) as usize, cx),
            "commit_file" => {
                let (Some(h), Some((hash, Some(files)))) = (&self.history, &self.open_commit) else { return };
                let Some(commit) = h.commits.iter().find(|c| c.hash == *hash).cloned() else { return };
                if let Some(file) = files.get(arg.as_u64().unwrap_or(0) as usize).cloned() {
                    cx.emit(GitPanelEvent::OpenCommitDiff { root: h.root.clone(), commit, file });
                }
            }
            "commit_dir" => self.toggle_commit_dir(arg.as_str().unwrap_or("").to_string(), cx),
            "more" => self.show_more(cx),
            _ => {}
        }
    }
}

/// git's "[main 1a2b3c4] Fix typo" as "Committed 1a2b3c4: Fix typo."
fn commit_note(summary: &str) -> String {
    match summary.strip_prefix('[').and_then(|r| r.split_once("] ")) {
        Some((head, subject)) => format!("Committed {}: {subject}", head.rsplit(' ').next().unwrap_or(head)),
        None => "Committed.".into(),
    }
}

/// The branch name, or "Detached at 1a2b3c4", or "No commits yet". A rebase works on a detached
/// commit until it is done: its branch is named instead, as the one being worked on.
fn head_label(s: &Status) -> String {
    if let (None, Some(git::Stopped::Rebase { branch: Some(branch), .. })) = (&s.branch, &s.stopped) {
        return format!("Rebasing {branch}");
    }
    s.branch.clone().unwrap_or_else(|| match &s.commit {
        Some(sha) => format!("Detached at {}", &sha[..sha.len().min(7)]),
        None => "No commits yet".into(),
    })
}

/// With its first letter in upper case, to begin a sentence with.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn ref_pill(r: &RefLabel) -> AnyElement {
    let (text, fg, bg) = match r {
        RefLabel::Branch { name, head: true } => (name.clone(), theme::AMBER, ca(theme::AMBER, 0.16)),
        RefLabel::Branch { name, .. } => (name.clone(), theme::BLUE, ca(theme::BLUE, 0.14)),
        RefLabel::Remote(name) => (name.clone(), theme::MUTED, ca(theme::MUTED, 0.12)),
        RefLabel::Tag(t) => (t.clone(), theme::VIOLET, ca(theme::VIOLET, 0.14)),
    };
    div()
        .flex_none()
        .max_w(px(110.))
        .truncate()
        .px(px(5.))
        .h(px(17.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .bg(bg)
        .text_size(px(11.))
        .text_color(c(fg))
        .child(text)
        .into_any_element()
}

/// The graph part of a history row: lines and the commit's dot, or just the lanes that run past (for
/// the rows under an open commit).
struct GraphCell {
    row: Option<GraphRow>,
    below: Vec<(usize, usize)>,
    head: bool,
    lanes: usize,
    /// Extra room after the lanes.
    pad: f32,
}

/// Each row is as wide as the lanes it draws, so text starts right after the graph.
fn graph_cell(row: Option<&GraphRow>, head: bool) -> GraphCell {
    GraphCell { row: row.cloned(), below: vec![], head, lanes: row.map_or(1, |r| r.width.min(MAX_LANES)), pad: 0. }
}

impl GraphCell {
    fn below(mut self, below: &[(usize, usize)]) -> Self {
        self.below = below.to_vec();
        self.lanes = below.iter().map(|(col, _)| col + 1).max().unwrap_or(1).min(MAX_LANES);
        self
    }

    fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }
}

impl IntoElement for GraphCell {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        let GraphCell { row, below, head, lanes, pad } = self;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let x = |col: usize| bounds.origin.x + px(6. + LANE_W * col as f32 + LANE_W / 2.);
                let y = |pos: u8| bounds.origin.y + bounds.size.height * (pos as f32 / 2.);
                let color = |i: usize| c(LANE_COLORS[i % LANE_COLORS.len()]);
                let mut stroke = |from: Point<Pixels>, to: Point<Pixels>, ctrl: Option<Point<Pixels>>, color: Hsla| {
                    let mut b = PathBuilder::stroke(px(1.5));
                    b.move_to(from);
                    match ctrl {
                        Some(ctrl) => b.curve_to(to, ctrl),
                        None => b.line_to(to),
                    }
                    if let Ok(path) = b.build() {
                        window.paint_path(path, color);
                    }
                };
                // Lanes past the last drawn one are folded into it, in a faint colour.
                let last = MAX_LANES - 1;
                let lane = |col: usize| col.min(last);
                let tint = |col: usize, i: usize| if col >= last { ca(theme::MUTED, 0.5) } else { color(i) };
                let Some(row) = &row else {
                    for &(col, lc) in &below {
                        stroke(point(x(lane(col)), y(0)), point(x(lane(col)), y(2)), None, tint(col, lc));
                    }
                    return;
                };
                for s in &row.segments {
                    let (from, to) = (point(x(lane(s.from.0)), y(s.from.1)), point(x(lane(s.to.0)), y(s.to.1)));
                    // Bend into the commit from above, and out of it sideways before going down.
                    let ctrl = (from.x != to.x).then(|| if s.from.1 == 0 { point(from.x, to.y) } else { point(to.x, from.y) });
                    stroke(from, to, ctrl, tint(s.from.0.max(s.to.0), s.color));
                }
                {
                    let center = point(x(lane(row.col)), y(1));
                    let dot = |r: f32| Bounds::new(point(center.x - px(r), center.y - px(r)), size(px(2. * r), px(2. * r)));
                    if head {
                        window.paint_quad(fill(dot(5.5), c(theme::TEXT)).corner_radii(px(5.5)));
                    }
                    window.paint_quad(fill(dot(4.), color(row.color)).corner_radii(px(4.)));
                }
            },
        )
        .w(px(12. + LANE_W * lanes as f32 + pad))
        .h_full()
        .flex_none()
        .into_any_element()
    }
}

fn note(lines: &[&'static str]) -> AnyElement {
    div()
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .text_color(c(theme::MUTED))
        .children(lines.iter().enumerate().map(|(i, l)| div().when(i > 0, |d| d.text_color(c(theme::FAINT))).child(*l)))
        .into_any_element()
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.block {
            return self.render_block(cx);
        }
        let in_repo = self.status.is_some();
        let (title, sync) = match &self.status {
            None => (div().child("Git").into_any_element(), None),
            Some(s) => {
                // A long branch name is cut with an ellipsis (the full name in its tooltip), so the
                // buttons beside it stay visible and clickable.
                let label = head_label(s);
                (
                    div()
                        .id("git-head")
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tooltip(ui::tooltip(label.clone()))
                        .child(ui::icon("icons/git-branch.svg", 14.).flex_none().text_color(c(theme::AMBER)))
                        .child(div().min_w_0().truncate().child(label))
                        .into_any_element(),
                    self.sync_buttons(s, cx),
                )
            }
        };
        let banner = self.status.as_ref().and_then(|s| self.stopped_banner(s, cx));
        let body: AnyElement = match (&self.status, self.tab) {
            (None, _) if !self.loaded => note(&["Reading git status…"]),
            (None, _) => note(&["This folder is not in a git repository.", "Run git init in the terminal to start one."]),
            (Some(_), Tab::History) => {
                let list = match &self.history {
                    None => note(&["Reading the history…"]),
                    Some(h) if h.commits.is_empty() => note(&["No commits yet."]),
                    Some(_) => {
                        uniform_list("git-history", self.history_rows().len(), cx.processor(Self::render_history_rows)).flex_1().py(px(4.)).into_any_element()
                    }
                };
                let line = self.status_line(cx).map(|line| line.flex_none().px(px(10.)).py(px(8.)).border_b_1().border_color(c(theme::LINE)));
                if banner.is_none() && line.is_none() {
                    list
                } else {
                    div().flex_1().min_h_0().flex().flex_col().children(banner).children(line).child(list).into_any_element()
                }
            }
            (Some(s), Tab::Changes) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(banner)
                .children(self.commit_box(s, cx))
                .child(
                    div()
                        .id("git-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .pb(px(16.))
                        .children(self.changes_header(&s.files, cx))
                        .child(self.file_rows(cx))
                        .when(s.files.is_empty(), |d| d.child(note(&["No changes.", "Your files match the last commit."]))),
                )
                .into_any_element(),
        };
        let count = self.status.as_ref().map(|s| s.files.len()).filter(|n| *n > 0);
        let tab = |id: &'static str, label: &'static str, which: Tab, badge: Option<usize>, cx: &mut Context<Self>| {
            let on = self.tab == which;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(10.))
                .rounded(px(6.))
                .text_size(px(12.5))
                .when(on, |d| d.bg(c(theme::RAISED)).text_color(c(theme::TEXT)))
                .when(!on, |d| d.text_color(c(theme::MUTED)).hover(|s| s.text_color(c(theme::TEXT))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(which, cx)))
                .child(label)
                .when_some(badge, |d, n| d.child(div().text_size(px(11.)).text_color(c(theme::FAINT)).child(n.to_string())))
        };
        let tree = self.tree;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::panel_header(
                div().min_w_0().flex().items_center().gap(px(10.)).child(title).children(sync),
                div()
                    .flex()
                    .flex_none()
                    .gap(px(1.))
                    // One choice for both tabs: changed files and a commit's files.
                    .when(in_repo, |d| {
                        d.child(
                            icon_button(
                                "git-view",
                                if tree { "icons/list.svg" } else { "icons/list-tree.svg" },
                                if tree { "View as list" } else { "View as tree" },
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.set_tree(!tree, cx))),
                        )
                    })
                    .child(
                        icon_button("git-refresh", "icons/refresh-cw.svg", "Fetch and refresh")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_and_fetch(cx))),
                    ),
            ))
            .when(in_repo, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(2.))
                        .px(px(8.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(c(theme::LINE))
                        .child(tab("git-tab-changes", "Changes", Tab::Changes, count, cx))
                        .child(tab("git-tab-history", "History", Tab::History, None, cx))
                        .when(self.tab == Tab::History && self.history_loading && self.history.is_some(), |d| {
                            d.child(div().ml_auto().text_size(px(11.)).text_color(c(theme::FAINT)).flex().items_center().child("Updating…"))
                        }),
                )
            })
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own #[test] macro would replace the standard one.
    use super::{TreeItem, file_tree, short_age};
    use crate::git::{Code, FileStatus, Kind};

    fn file(path: &str) -> FileStatus {
        FileStatus { path: path.into(), orig_path: None, index: Code::Modified, worktree: Code::Unchanged, kind: Kind::Tracked }
    }

    #[test]
    fn revert_folder_prompt_names_the_files_it_deletes() {
        use super::revert_folder_prompt;
        let untracked = |p: &str| FileStatus { kind: Kind::Untracked, index: Code::Untracked, worktree: Code::Untracked, ..file(p) };
        let added = |p: &str| FileStatus { index: Code::Added, ..file(p) };

        let (q, detail, button) = revert_folder_prompt("src", &[file("src/a.rs"), file("src/b.rs")], true);
        assert_eq!(q, "Revert 2 files in src/?");
        assert_eq!(detail, "Changes to 2 files, staged or not, will be lost: they will match the last commit again.");
        assert_eq!(button, "Revert");

        let (q, detail, button) = revert_folder_prompt("src/util", &[file("src/util/a.rs"), untracked("src/util/new.rs"), added("src/util/x/added.rs")], true);
        assert_eq!(q, "Revert 3 files in src/util/?");
        assert!(detail.starts_with("Changes to 1 file, staged or not"), "{detail}");
        assert!(detail.ends_with("2 new files will be deleted, and can't be brought back: new.rs, added.rs."), "{detail}");
        assert_eq!(button, "Revert and delete");

        let many: Vec<FileStatus> = (0..7).map(|i| untracked(&format!("d/f{i}"))).collect();
        let (_, detail, _) = revert_folder_prompt("d", &many, true);
        assert!(detail.ends_with("f0, f1, f2, f3, f4 and 2 more."), "{detail}");
        // Before the first commit, every file is new.
        let (_, detail, _) = revert_folder_prompt("d", &[file("d/a")], false);
        assert!(detail.starts_with("1 new file will be deleted"), "{detail}");
    }

    #[test]
    fn builds_a_folder_tree_with_single_folder_chains_joined() {
        let files = [file("README.md"), file("src/app.rs"), file("src/ui/button.rs"), file("docs/guide/intro.md")];
        let tree = file_tree(&files, &|_| false);
        assert_eq!(
            tree,
            vec![
                TreeItem::Dir { path: "docs/guide".into(), label: "docs/guide".into(), depth: 0, open: true },
                TreeItem::File { ix: 3, depth: 1 },
                TreeItem::Dir { path: "src".into(), label: "src".into(), depth: 0, open: true },
                TreeItem::Dir { path: "src/ui".into(), label: "ui".into(), depth: 1, open: true },
                TreeItem::File { ix: 2, depth: 2 },
                TreeItem::File { ix: 1, depth: 1 },
                TreeItem::File { ix: 0, depth: 0 },
            ]
        );
        let closed = file_tree(&files, &|p| p == "src");
        assert!(closed.contains(&TreeItem::Dir { path: "src".into(), label: "src".into(), depth: 0, open: false }));
        assert!(!closed.iter().any(|t| matches!(t, TreeItem::File { ix: 1 | 2, .. })));
    }

    #[test]
    fn a_commits_files_as_a_list_or_a_tree() {
        use super::{HistoryRow, commit_file_rows};
        let files = [file("src/app.rs"), file("src/ui/button.rs"), file("README.md")];
        assert_eq!(commit_file_rows(4, &files, false, &|_| false), vec![HistoryRow::File(4, 0), HistoryRow::File(4, 1), HistoryRow::File(4, 2)]);
        assert_eq!(
            commit_file_rows(4, &files, true, &|_| false),
            vec![
                HistoryRow::Tree(4, TreeItem::Dir { path: "src".into(), label: "src".into(), depth: 0, open: true }),
                HistoryRow::Tree(4, TreeItem::Dir { path: "src/ui".into(), label: "ui".into(), depth: 1, open: true }),
                HistoryRow::Tree(4, TreeItem::File { ix: 1, depth: 2 }),
                HistoryRow::Tree(4, TreeItem::File { ix: 0, depth: 1 }),
                HistoryRow::Tree(4, TreeItem::File { ix: 2, depth: 0 }),
            ]
        );
        // A closed folder keeps its row and hides what is in it.
        assert_eq!(
            commit_file_rows(4, &files, true, &|p| p == "src"),
            vec![
                HistoryRow::Tree(4, TreeItem::Dir { path: "src".into(), label: "src".into(), depth: 0, open: false }),
                HistoryRow::Tree(4, TreeItem::File { ix: 2, depth: 0 }),
            ]
        );
    }

    #[test]
    fn short_ages() {
        let now = 1_000_000_000;
        assert_eq!(short_age(now - 10, now), "now");
        assert_eq!(short_age(now - 300, now), "5m");
        assert_eq!(short_age(now - 3 * 3600, now), "3h");
        assert_eq!(short_age(now - 2 * 86_400, now), "2d");
        assert_eq!(short_age(now - 21 * 86_400, now), "3w");
        assert_eq!(short_age(now - 120 * 86_400, now), "4mo");
        assert_eq!(short_age(now - 800 * 86_400, now), "2y");
    }
}
