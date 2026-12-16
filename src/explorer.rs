//! Folder tree for the active terminal's project, with a search box (file names and text in files),
//! new files and folders, and rows that can be dragged onto a terminal to type their path. Folders are
//! read in the background when opened; only the rows on screen are built. A workspace shows each of
//! its projects' folders as a row of the tree, which folds away.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::paths;
use crate::search::{self, Found};
use crate::theme::{self, c};
use crate::ui::{self, icon_button};

const ROW_H: f32 = 25.;
const HIDDEN: [&str; 2] = [".git", ".DS_Store"];
const MAX_ENTRIES: usize = 5_000;
/// Wait this long after the last keystroke before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(150);

pub enum ExplorerEvent {
    /// Look at a file in the preview tab, at a 1-based line when given.
    PreviewFile(PathBuf, Option<u32>),
    /// Open a file in a tab of its own, at a 1-based line when given.
    OpenFile(PathBuf, Option<u32>),
    NewTerminal(PathBuf),
}

/// A file or folder dragged out of the tree. Dropped on a terminal, it types the path.
pub struct DraggedPath(pub PathBuf);

#[derive(Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    is_link: bool,
}

enum Row {
    /// One of a workspace's folders.
    Root {
        path: PathBuf,
        open: bool,
    },
    Item {
        entry: Entry,
        depth: usize,
    },
    Note {
        text: String,
        depth: usize,
    },
    /// The name box for a new file or folder.
    Create {
        depth: usize,
    },
}

/// One row of search results.
enum Hit {
    Heading(String),
    File { path: PathBuf, name: String, dir: String },
    Line { path: PathBuf, line: u32, text: String, hit: Range<usize> },
    Note(String),
}

/// A new file or folder whose name is being typed.
struct Creating {
    dir: PathBuf,
    is_dir: bool,
    input: Entity<InputState>,
    error: Option<String>,
    _sub: Subscription,
}

/// The file or folder last clicked or opened.
struct Selected {
    path: PathBuf,
    is_dir: bool,
}

pub struct Explorer {
    /// The folders shown: a project's one, or each of a workspace's projects'.
    roots: Vec<PathBuf>,
    /// The active terminal's project: the folder the header's buttons work in and new items go in
    /// when nothing is selected.
    root: Option<PathBuf>,
    /// A workspace's name. Its folders are then rows of the tree.
    workspace: Option<String>,
    /// A workspace's folders folded away.
    closed_roots: HashSet<PathBuf>,
    expanded: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Result<Vec<Entry>, String>>,
    rows: Vec<Row>,
    active_file: Option<PathBuf>,
    /// The header's New file and New folder buttons create in the selected folder, or next to the
    /// selected file. None: in the project's folder.
    selected: Option<Selected>,
    /// Those two buttons' tooltips, which name the folder when it is not the project's.
    new_tips: [SharedString; 2],
    /// The file or folder to scroll to once the folders it is in have been read.
    revealing: Option<PathBuf>,
    /// A row took the click under way, so the list around it does not clear the selection.
    row_clicked: bool,
    scroll: UniformListScrollHandle,
    loading: bool,
    search_input: Entity<InputState>,
    query: String,
    hits: Vec<Hit>,
    searching: bool,
    search_task: Option<Task<()>>,
    cancel: Arc<AtomicBool>,
    creating: Option<Creating>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ExplorerEvent> for Explorer {}

/// What a click on a file asks for. The first click of a double-click previews the file like any
/// other, so a single click never waits to see whether a second one follows.
fn clicked(e: &ClickEvent, path: PathBuf, line: Option<u32>) -> ExplorerEvent {
    if e.click_count() >= 2 { ExplorerEvent::OpenFile(path, line) } else { ExplorerEvent::PreviewFile(path, line) }
}

/// Natural order: "file2" before "file10", ignoring case.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(d) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(d);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(d) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(d);
                    bi.next();
                }
                let ord = na.trim_start_matches('0').len().cmp(&nb.trim_start_matches('0').len()).then(na.cmp(&nb));
                if ord.is_ne() {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord.is_ne() {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

fn read_dir(dir: &Path) -> Result<Vec<Entry>, String> {
    let read = std::fs::read_dir(dir).map_err(|_| "Can't read this folder.".to_string())?;
    let mut out: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter(|e| !HIDDEN.contains(&e.file_name().to_string_lossy().as_ref()))
        .map(|e| {
            let path = e.path();
            let ft = e.file_type().ok();
            let is_link = ft.is_some_and(|t| t.is_symlink());
            let is_dir = if is_link { path.is_dir() } else { ft.is_some_and(|t| t.is_dir()) };
            Entry { name: e.file_name().to_string_lossy().into_owned(), path, is_dir, is_link }
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.name, &b.name)));
    Ok(out)
}

/// Creates `name` inside `dir`: a folder, or an empty file. `name` may contain folders ("src/new.rs");
/// missing ones are made too. Returns the new path, or a message to show.
fn create_entry(dir: &Path, name: &str, is_dir: bool) -> Result<PathBuf, String> {
    let rel = Path::new(name);
    if rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err("Use a name inside this folder.".into());
    }
    let path = dir.join(rel);
    if path.symlink_metadata().is_ok() {
        return Err(format!("“{name}” already exists."));
    }
    let made = if is_dir {
        std::fs::create_dir_all(&path)
    } else {
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(|_| ()))
    };
    made.map(|_| path).map_err(|e| format!("Couldn't create it: {e}."))
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search files").clean_on_escape());
        let sub = cx.subscribe_in(&search_input, window, |this, input, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                this.set_query(query, cx);
            }
        });
        Explorer {
            roots: vec![],
            root: None,
            workspace: None,
            closed_roots: HashSet::new(),
            expanded: HashSet::new(),
            cache: HashMap::new(),
            rows: vec![],
            active_file: None,
            selected: None,
            new_tips: ["New file".into(), "New folder".into()],
            revealing: None,
            row_clicked: false,
            scroll: UniformListScrollHandle::new(),
            loading: false,
            search_input,
            query: String::new(),
            hits: vec![],
            searching: false,
            search_task: None,
            cancel: Arc::new(AtomicBool::new(false)),
            creating: None,
            _subs: vec![sub],
        }
    }

    /// Show `roots`: a project's folder, or with `workspace` named, each of a workspace's projects'.
    /// `root` is the active terminal's, which the header's buttons work in.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, root: PathBuf, workspace: Option<String>, cx: &mut Context<Self>) {
        let same = self.roots == roots && self.workspace == workspace;
        if same && self.root.as_ref() == Some(&root) {
            return;
        }
        self.root = Some(root);
        if same {
            // Another tab of the same workspace: only where new items go changed.
            let selected = self.selected.take();
            self.select(selected);
            cx.notify();
            return;
        }
        let selected = self.selected.take().filter(|s| roots.iter().any(|r| s.path.starts_with(r)));
        self.roots = roots;
        self.workspace = workspace;
        self.select(selected);
        self.cache.clear();
        self.rows.clear();
        self.creating = None;
        self.refresh(cx);
    }

    /// The shown folder that `path` is in (the innermost, if one holds another).
    fn root_of(&self, path: &Path) -> Option<&PathBuf> {
        self.roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count())
    }

    /// Tree rows, or search results while searching (for tests).
    pub fn row_names(&self) -> Vec<String> {
        if !self.query.is_empty() {
            return self
                .hits
                .iter()
                .map(|h| match h {
                    Hit::Heading(t) | Hit::Note(t) => format!("# {t}"),
                    Hit::File { name, dir, .. } => format!("{dir}/{name}"),
                    Hit::Line { line, text, .. } => format!("  {line}: {text}"),
                })
                .collect();
        }
        self.rows
            .iter()
            .filter_map(|r| match r {
                Row::Root { path, open } => Some(format!("[{}]{}", paths::file_name(path), if *open { "" } else { " folded" })),
                Row::Item { entry, depth } => Some(format!("{}{}", "  ".repeat(*depth), entry.name)),
                Row::Create { depth } => Some(format!("{}[new]", "  ".repeat(*depth))),
                Row::Note { .. } => None,
            })
            .collect()
    }

    pub fn set_active_file(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.active_file != path {
            // The file shown in the editor is the one selected, wherever it was opened from.
            if let Some(path) = &path {
                self.select(Some(Selected { path: path.clone(), is_dir: false }));
            }
            self.active_file = path;
            cx.notify();
        }
    }

    /// Select a file or folder, or nothing. The header's buttons create there from now on, and
    /// their tooltips say so. (Kept as text: the header is drawn on every frame.)
    fn select(&mut self, selected: Option<Selected>) {
        self.selected = selected;
        // In a workspace the folder is always named: there are several.
        let named = |d: &PathBuf| self.workspace.is_some() || Some(d) != self.root.as_ref();
        let place = self.create_dir().filter(named).map(|d| format!(" in {}", paths::file_name(&d))).unwrap_or_default();
        self.new_tips = [format!("New file{place}").into(), format!("New folder{place}").into()];
    }

    /// The folder the header's New file and New folder buttons create in: the selected folder, the
    /// folder of the selected file, or the active terminal's project folder.
    pub fn create_dir(&self) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        let dir = self.selected.as_ref().and_then(|s| if s.is_dir { Some(s.path.as_path()) } else { s.path.parent() });
        Some(dir.filter(|d| self.root_of(d).is_some()).unwrap_or(root).to_path_buf())
    }

    /// The selected file or folder (for tests).
    pub fn selected(&self) -> Option<PathBuf> {
        self.selected.as_ref().map(|s| s.path.clone())
    }

    /// Select nothing, so new items go in the project's folder.
    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_some() {
            self.select(None);
            cx.notify();
        }
    }

    /// The header's New file or New folder button: a name box in the folder new items go in.
    pub fn create_here(&mut self, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut dir) = self.create_dir() else { return };
        if !dir.is_dir() {
            // The selected folder was deleted since: back to the project's.
            self.select(None);
            match self.root.clone() {
                Some(root) => dir = root,
                None => return,
            }
        }
        self.start_create(dir, is_dir, window, cx);
    }

    /// Show `path` in the tree: unfold the folders it is in (and a folder itself), select it and
    /// scroll to it. False when it is in none of the folders shown, so there is no row for it.
    pub fn reveal(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.root_of(path).cloned() else { return false };
        let is_dir = path.is_dir();
        self.closed_roots.remove(&root);
        let inside = if is_dir { Some(path) } else { path.parent() };
        for dir in inside.into_iter().flat_map(Path::ancestors).take_while(|d| *d != root && d.starts_with(&root)) {
            self.expanded.insert(dir.to_path_buf());
        }
        self.select(Some(Selected { path: path.to_path_buf(), is_dir }));
        self.revealing = Some(path.to_path_buf());
        // Search results are shown in the tree's place.
        if !self.query.is_empty() {
            self.set_search_text("", window, cx);
        }
        self.refresh_tree(cx);
        true
    }

    /// Re-read the root and every open folder in the background, keeping what is open. A search
    /// in progress runs again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_tree(cx);
        if !self.query.is_empty() {
            self.run_search(cx);
        }
    }

    /// Reads the open folders again (files changed on disk). A search is left as it is: running it
    /// on every change an agent makes would cost far more than the folders.
    pub fn refresh_tree(&mut self, cx: &mut Context<Self>) {
        if self.roots.is_empty() {
            return;
        }
        let mut dirs = self.roots.clone();
        dirs.extend(self.expanded.iter().filter(|p| self.root_of(p).is_some()).cloned());
        dirs.sort();
        dirs.dedup();
        self.load(dirs, true, cx);
    }

    fn load(&mut self, dirs: Vec<PathBuf>, replace: bool, cx: &mut Context<Self>) {
        self.loading = true;
        let task = cx.background_spawn(async move {
            dirs.into_iter()
                .map(|d| {
                    let r = read_dir(&d);
                    (d, r)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |this, cx| {
                if replace {
                    // A folder opened since this started is not among the results: it keeps its rows.
                    let expanded = &this.expanded;
                    this.cache.retain(|dir, _| expanded.contains(dir));
                }
                this.cache.extend(results);
                this.loading = false;
                this.rebuild();
                // Once its folder has been read it was scrolled to, or is not listed. (A folder shown
                // at the top is in none that is read.)
                let read = |p: &PathBuf| this.roots.contains(p) || p.parent().is_some_and(|d| this.cache.contains_key(d));
                if this.revealing.as_ref().is_some_and(read) {
                    this.revealing = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild(&mut self) {
        let mut rows = vec![];
        if self.workspace.is_some() {
            for root in &self.roots {
                let open = !self.closed_roots.contains(root);
                rows.push(Row::Root { path: root.clone(), open });
                if open {
                    self.walk(root, 1, &mut rows);
                }
            }
        } else if let Some(root) = self.roots.first() {
            self.walk(root, 0, &mut rows);
        }
        self.rows = rows;
        let revealed = self.revealing.as_ref().and_then(|path| {
            self.rows.iter().position(|r| match r {
                Row::Root { path: p, .. } => p == path,
                Row::Item { entry, .. } => entry.path == *path,
                _ => false,
            })
        });
        if let Some(ix) = revealed {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        if let Some(ix) = self.rows.iter().position(|r| matches!(r, Row::Create { .. })) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    fn walk(&self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        let creating_here = self.creating.as_ref().filter(|c| c.dir == dir);
        if let Some(c) = creating_here {
            rows.push(Row::Create { depth });
            if let Some(e) = &c.error {
                rows.push(Row::Note { text: e.clone(), depth });
            }
        }
        match self.cache.get(dir) {
            None => {}
            Some(Err(e)) => rows.push(Row::Note { text: e.clone(), depth }),
            Some(Ok(entries)) if entries.is_empty() && self.roots.iter().any(|r| r == dir) && creating_here.is_none() => {
                rows.push(Row::Note { text: "This folder is empty.".into(), depth })
            }
            Some(Ok(entries)) => {
                for e in entries.iter().take(MAX_ENTRIES) {
                    rows.push(Row::Item { entry: e.clone(), depth });
                    if e.is_dir && self.expanded.contains(&e.path) {
                        self.walk(&e.path, depth + 1, rows);
                    }
                }
                if entries.len() > MAX_ENTRIES {
                    rows.push(Row::Note { text: format!("{} more items not shown.", entries.len() - MAX_ENTRIES), depth });
                }
            }
        }
    }

    fn click(&mut self, ix: usize, e: &ClickEvent, cx: &mut Context<Self>) {
        if let Some(Row::Root { path, .. }) = self.rows.get(ix) {
            // A workspace's folder folds and unfolds, and new items go in it.
            let path = path.clone();
            if !self.closed_roots.remove(&path) {
                self.closed_roots.insert(path.clone());
            }
            self.select(Some(Selected { path, is_dir: true }));
            self.rebuild();
            cx.notify();
            return;
        }
        let Some(Row::Item { entry, .. }) = self.rows.get(ix) else { return };
        let entry = entry.clone();
        self.select(Some(Selected { path: entry.path.clone(), is_dir: entry.is_dir }));
        if entry.is_dir {
            if !self.expanded.remove(&entry.path) {
                self.expanded.insert(entry.path.clone());
                if !self.cache.contains_key(&entry.path) {
                    self.load(vec![entry.path], false, cx);
                    return;
                }
            }
            self.rebuild();
            cx.notify();
        } else {
            cx.emit(clicked(e, entry.path, None));
        }
    }

    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.select(None);
        let roots = self.roots.clone();
        self.expanded.retain(|p| !roots.iter().any(|r| p.starts_with(r)));
        self.rebuild();
        cx.notify();
    }

    // ---------- search ----------

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.run_search(cx);
    }

    /// Searches for the current query after a short pause; a newer query cancels an older search.
    fn run_search(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.search_task = None;
        let query = self.query.trim().to_string();
        let roots = self.roots.clone();
        if query.is_empty() || roots.is_empty() {
            self.hits.clear();
            self.searching = false;
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.searching = true;
        cx.notify();
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let found = cx.background_spawn(async move { search_all(&roots, &query, &cancel) }).await;
            let _ = this.update(cx, |this, cx| {
                this.show_found(found);
                this.searching = false;
                cx.notify();
            });
        }));
    }

    fn show_found(&mut self, found: Found) {
        // A file's folder within its project's; in a workspace, after that folder's name.
        let rel_dir = |p: &Path| {
            let Some(root) = self.root_of(p) else { return String::new() };
            let rel = p.parent().and_then(|d| d.strip_prefix(root).ok()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            match &self.workspace {
                Some(_) if rel.is_empty() => paths::file_name(root),
                Some(_) => format!("{}/{rel}", paths::file_name(root)),
                None => rel,
            }
        };
        let file = |p: &Path| Hit::File { path: p.to_path_buf(), name: paths::file_name(p), dir: rel_dir(p) };
        let mut hits = vec![];
        if found.files.is_empty() && found.lines.is_empty() {
            hits.push(Hit::Note("No results.".into()));
        }
        if !found.files.is_empty() {
            hits.push(Hit::Heading(count(found.files.len(), "file name", "file names")));
            hits.extend(found.files.iter().map(|p| file(p)));
        }
        if !found.lines.is_empty() {
            let files = found.lines.iter().map(|h| &h.path).collect::<HashSet<_>>().len();
            hits.push(Hit::Heading(format!("{} in {}", count(found.lines.len(), "line", "lines"), count(files, "file", "files"))));
            let mut last: Option<&Path> = None;
            for h in &found.lines {
                if last != Some(h.path.as_path()) {
                    hits.push(file(&h.path));
                    last = Some(&h.path);
                }
                hits.push(Hit::Line { path: h.path.clone(), line: h.line, text: h.text.clone(), hit: h.hit.clone() });
            }
        }
        if found.truncated {
            hits.push(Hit::Note(format!("Showing {} of the matching lines. Type more to narrow it down.", search::MAX_LINES)));
        }
        self.hits = hits;
    }

    /// Types `text` into the search box (for tests).
    pub fn set_search_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
        self.set_query(text.to_string(), cx);
    }

    // ---------- new files and folders ----------

    /// Shows a name box for a new file or folder at the top of `dir` (opening it in the tree).
    pub fn start_create(&mut self, dir: PathBuf, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            self.search_input.update(cx, |s, cx| s.clean(window, cx));
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(if is_dir { "Folder name" } else { "File name" }));
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| match e {
            InputEvent::PressEnter { .. } => this.finish_create(true, cx),
            InputEvent::Blur => this.finish_create(false, cx),
            InputEvent::Change => {
                if let Some(c) = this.creating.as_mut().filter(|c| c.error.is_some()) {
                    c.error = None;
                    this.rebuild();
                    cx.notify();
                }
            }
            _ => {}
        });
        self.creating = Some(Creating { dir: dir.clone(), is_dir, input, error: None, _sub: sub });
        if self.roots.contains(&dir) {
            self.closed_roots.remove(&dir);
        } else {
            self.expanded.insert(dir.clone());
        }
        if self.cache.contains_key(&dir) {
            self.rebuild();
            cx.notify();
        } else {
            self.load(vec![dir], false, cx);
        }
    }

    /// Enter creates the file or folder (or shows why not). Leaving the box creates it when the
    /// name works and otherwise drops it.
    fn finish_create(&mut self, enter: bool, cx: &mut Context<Self>) {
        let Some(c) = self.creating.as_mut() else { return };
        let name = c.input.read(cx).value().trim().to_string();
        let result = if name.is_empty() { Err(String::new()) } else { create_entry(&c.dir, &name, c.is_dir) };
        match result {
            Err(msg) if enter && !msg.is_empty() => c.error = Some(msg),
            Err(_) => self.creating = None,
            Ok(path) => {
                let (dir, is_dir) = (c.dir.clone(), c.is_dir);
                self.creating = None;
                // Open every folder between the parent and the new item, then read them again.
                let mut dirs = vec![dir.clone()];
                let mut d = path.parent();
                while let Some(p) = d.filter(|p| p.starts_with(&dir) && *p != dir) {
                    self.expanded.insert(p.to_path_buf());
                    dirs.push(p.to_path_buf());
                    d = p.parent();
                }
                self.load(dirs, false, cx);
                if is_dir {
                    // The next new item goes inside it, as after clicking it.
                    self.select(Some(Selected { path, is_dir: true }));
                } else {
                    // Opened, it becomes the selected file.
                    cx.emit(ExplorerEvent::OpenFile(path, None));
                }
            }
        }
        self.rebuild();
        cx.notify();
    }

    fn cancel_create(&mut self, cx: &mut Context<Self>) {
        if self.creating.take().is_some() {
            self.rebuild();
            cx.notify();
        }
    }

    /// Names the item being created (for tests).
    pub fn set_create_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &self.creating {
            c.input.update(cx, |s, cx| s.set_value(name.to_string(), window, cx));
        }
    }

    // ---------- rows ----------

    fn render_rows(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let me = cx.weak_entity();
        range
            .filter_map(|ix| {
                let row = self.rows.get(ix)?;
                Some(match row {
                    Row::Note { text, depth } => note(text.clone(), *depth),
                    Row::Root { path, open } => {
                        let selected = self.selected.as_ref().is_some_and(|s| s.path == *path);
                        let name = paths::file_name(path);
                        let (me, full, term, drag) = (me.clone(), path.clone(), path.clone(), path.clone());
                        let label = name.clone();
                        div()
                            .id(("tree-root", ix))
                            .group("tree-row")
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .pl(px(8.))
                            .pr(px(8.))
                            .when(selected, |d| d.bg(c(theme::RAISED)))
                            .when(!selected, |d| d.hover(|s| s.bg(c(theme::HOVER))))
                            .tooltip(ui::tooltip(paths::tildify(path, &paths::home())))
                            .on_click(cx.listener(move |this, e, _, cx| {
                                this.row_clicked = true;
                                this.click(ix, e, cx);
                            }))
                            .on_drag(DraggedPath(drag), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at)))
                            .context_menu(move |menu, _, _| {
                                let (me2, target2) = (me.clone(), full.clone());
                                let (me, target) = (me.clone(), full.clone());
                                menu.item(PopupMenuItem::new("New file…").on_click(move |_, window, cx| {
                                    let _ = me.update(cx, |this, cx| this.start_create(target.clone(), false, window, cx));
                                }))
                                .item(PopupMenuItem::new("New folder…").on_click(move |_, window, cx| {
                                    let _ = me2.update(cx, |this, cx| this.start_create(target2.clone(), true, window, cx));
                                }))
                                .separator()
                                .item(PopupMenuItem::new("Copy path").on_click({
                                    let full = full.clone();
                                    move |_, _, cx| copy_path(&full, cx)
                                }))
                                .item(PopupMenuItem::new("Show in Finder").on_click({
                                    let full = full.clone();
                                    move |_, _, cx| cx.reveal_path(&full)
                                }))
                            })
                            .child(
                                div()
                                    .text_color(c(theme::FAINT))
                                    .child(ui::icon(if *open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }, 12.)),
                            )
                            .child(div().text_color(c(theme::MUTED)).child(ui::icon("icons/folder-git-2.svg", 14.)))
                            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT)).child(name))
                            .child(
                                div().id(("root-term", ix)).invisible().group_hover("tree-row", |s| s.visible()).child(
                                    icon_button(("root-term-btn", ix), "icons/terminal.svg", "Open a terminal here")
                                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ExplorerEvent::NewTerminal(term.clone())))),
                                ),
                            )
                            .into_any_element()
                    }
                    Row::Create { depth } => {
                        let new = self.creating.as_ref()?;
                        div()
                            .id(("tree-new", ix))
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .pl(px(10. + *depth as f32 * 14.))
                            .pr(px(8.))
                            .on_click(cx.listener(|this, _, _, _| this.row_clicked = true))
                            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape" {
                                    this.cancel_create(cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .child(div().text_color(c(theme::FAINT)).child(ui::icon(if new.is_dir { "icons/folder.svg" } else { "icons/file.svg" }, 13.)))
                            .child(div().flex_1().min_w_0().child(Input::new(&new.input).small()))
                            .into_any_element()
                    }
                    Row::Item { entry, depth } => {
                        let open = entry.is_dir && self.expanded.contains(&entry.path);
                        let active = self.active_file.as_ref() == Some(&entry.path);
                        let selected = self.selected.as_ref().is_some_and(|s| s.path == entry.path);
                        let dotfile = entry.name.starts_with('.');
                        let path = entry.path.clone();
                        let name_color = if active {
                            c(theme::TEXT_STRONG)
                        } else if dotfile {
                            c(theme::MUTED)
                        } else if entry.is_dir {
                            c(theme::TEXT_SOFT)
                        } else {
                            c(theme::TEXT)
                        };
                        let name = entry.name.clone();
                        // New items from the menu go in this folder, or next to this file.
                        let target = if entry.is_dir { entry.path.clone() } else { entry.path.parent().map(Path::to_path_buf).unwrap_or_default() };
                        let me = me.clone();
                        let full = entry.path.clone();
                        div()
                            .id(("tree-row", ix))
                            .group("tree-row")
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .pl(px(10. + *depth as f32 * 14.))
                            .pr(px(8.))
                            .when(active || selected, |d| d.bg(c(theme::RAISED)))
                            .when(!active && !selected, |d| d.hover(|s| s.bg(c(theme::HOVER))))
                            .on_click(cx.listener(move |this, e, _, cx| {
                                // Not also a click on the list around it, which selects nothing.
                                this.row_clicked = true;
                                this.click(ix, e, cx);
                            }))
                            .on_drag(DraggedPath(entry.path.clone()), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(name.clone(), at)))
                            .context_menu(move |menu, _, _| {
                                let (me2, target2) = (me.clone(), target.clone());
                                let (me, target) = (me.clone(), target.clone());
                                menu.item(PopupMenuItem::new("New file…").on_click(move |_, window, cx| {
                                    let _ = me.update(cx, |this, cx| this.start_create(target.clone(), false, window, cx));
                                }))
                                .item(PopupMenuItem::new("New folder…").on_click(move |_, window, cx| {
                                    let _ = me2.update(cx, |this, cx| this.start_create(target2.clone(), true, window, cx));
                                }))
                                .separator()
                                .item(PopupMenuItem::new("Copy path").on_click({
                                    let full = full.clone();
                                    move |_, _, cx| copy_path(&full, cx)
                                }))
                                .item(PopupMenuItem::new("Show in Finder").on_click({
                                    let full = full.clone();
                                    move |_, _, cx| cx.reveal_path(&full)
                                }))
                            })
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex()
                                    .justify_center()
                                    .text_color(c(theme::FAINT))
                                    .when(entry.is_dir, |d| d.child(ui::icon(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }, 12.))),
                            )
                            .child(div().flex_1().min_w_0().truncate().text_color(name_color).child(entry.name.clone()))
                            .when(entry.is_link, |d| d.child(div().text_size(px(10.5)).text_color(c(theme::FAINT)).child("link")))
                            .when(entry.is_dir, |d| {
                                d.child(
                                    div().id(("tree-term", ix)).invisible().group_hover("tree-row", |s| s.visible()).child(
                                        icon_button(("tree-term-btn", ix), "icons/terminal.svg", "Open a terminal here")
                                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ExplorerEvent::NewTerminal(path.clone())))),
                                    ),
                                )
                            })
                            .into_any_element()
                    }
                })
            })
            .collect()
    }

    fn render_hits(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|ix| {
                Some(match self.hits.get(ix)? {
                    Hit::Note(text) => note(text.clone(), 0),
                    Hit::Heading(text) => div()
                        .h(px(ROW_H))
                        .flex()
                        .items_end()
                        .pb(px(3.))
                        .px(px(12.))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(theme::MUTED))
                        .child(text.clone())
                        .into_any_element(),
                    Hit::File { path, name, dir } => {
                        let (open, drag) = (path.clone(), path.clone());
                        let label = name.clone();
                        div()
                            .id(("hit-file", ix))
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(12.))
                            .hover(|s| s.bg(c(theme::HOVER)))
                            .on_click(cx.listener(move |_, e, _, cx| cx.emit(clicked(e, open.clone(), None))))
                            .on_drag(DraggedPath(drag), move |_, at, _, cx| cx.new(|_| ui::DragLabel::new(label.clone(), at)))
                            .child(div().flex_none().text_color(c(theme::FAINT)).child(ui::icon("icons/file.svg", 13.)))
                            .child(div().flex_none().text_color(c(theme::TEXT)).child(name.clone()))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(c(theme::FAINT)).child(dir.clone()))
                            .into_any_element()
                    }
                    Hit::Line { path, line, text, hit } => {
                        let (open, line_no) = (path.clone(), *line);
                        let mark = HighlightStyle { color: Some(c(theme::TEXT_STRONG)), background_color: Some(c(theme::MATCH)), ..Default::default() };
                        div()
                            .id(("hit-line", ix))
                            .h(px(ROW_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pl(px(18.))
                            .pr(px(8.))
                            .hover(|s| s.bg(c(theme::HOVER)))
                            .on_click(cx.listener(move |_, e, _, cx| cx.emit(clicked(e, open.clone(), Some(line_no)))))
                            .child(div().w(px(30.)).flex_none().text_right().text_size(px(11.)).text_color(c(theme::FAINT)).child(line.to_string()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(c(theme::MUTED))
                                    .child(StyledText::new(text.clone()).with_highlights([(hit.clone(), mark)])),
                            )
                            .into_any_element()
                    }
                })
            })
            .collect()
    }
}

fn note(text: String, depth: usize) -> AnyElement {
    div().h(px(ROW_H)).pl(px(24. + depth as f32 * 14.)).flex().items_center().text_size(px(12.)).text_color(c(theme::FAINT)).child(text).into_any_element()
}

/// Searches each folder in turn as one search, within the limits of one.
fn search_all(roots: &[PathBuf], query: &str, cancel: &AtomicBool) -> Found {
    let mut all = Found::default();
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let found = search::search(root, query, cancel);
        all.files.extend(found.files);
        all.lines.extend(found.lines);
        all.truncated |= found.truncated;
    }
    all.files.truncate(search::MAX_FILES);
    if all.lines.len() > search::MAX_LINES {
        all.lines.truncate(search::MAX_LINES);
        all.truncated = true;
    }
    all
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Render for Explorer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let home = paths::home();
        // A workspace is named after its section; its folders are listed in the tooltip.
        let title = self.workspace.clone().or_else(|| self.root.as_ref().map(|r| paths::file_name(r))).unwrap_or_default();
        let tip = self.roots.iter().map(|r| paths::tildify(r, &home)).collect::<Vec<_>>().join("\n");
        let workspace = self.workspace.is_some();
        let root = self.root.clone();
        let root2 = self.root.clone();
        let searching = !self.query.trim().is_empty();
        let [new_file_tip, new_folder_tip] = self.new_tips.clone();
        let list = if searching {
            uniform_list("hits", self.hits.len(), cx.processor(Self::render_hits)).flex_1().py(px(4.)).into_any_element()
        } else {
            // A click on the empty part of the list selects nothing. The list's and a row's handlers
            // both see a click on a row, in no set order: the row marks it as taken.
            div()
                .id("tree-space")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.row_clicked = false))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !std::mem::take(&mut this.row_clicked) {
                        this.clear_selection(cx);
                    }
                }))
                .child(uniform_list("tree", self.rows.len(), cx.processor(Self::render_rows)).track_scroll(&self.scroll).flex_1().py(px(4.)))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::panel_header(
                div()
                    .id("explorer-title")
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .tooltip(ui::tooltip(tip))
                    .when(workspace, |d| d.child(ui::icon("icons/layers.svg", 14.).flex_none().text_color(c(theme::MUTED))))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title)),
                div()
                    .flex()
                    .gap(px(1.))
                    .child(
                        icon_button("ex-new-file", "icons/file-plus.svg", new_file_tip)
                            .on_click(cx.listener(|this, _, window, cx| this.create_here(false, window, cx))),
                    )
                    .child(
                        icon_button("ex-new-folder", "icons/folder-plus.svg", new_folder_tip)
                            .on_click(cx.listener(|this, _, window, cx| this.create_here(true, window, cx))),
                    )
                    // A workspace has several folders: each folder's row has these.
                    .when(!workspace, |d| {
                        d.child(icon_button("ex-term", "icons/terminal.svg", "Open a terminal in this folder").on_click(cx.listener(move |_, _, _, cx| {
                            if let Some(r) = &root {
                                cx.emit(ExplorerEvent::NewTerminal(r.clone()));
                            }
                        })))
                        .child(icon_button("ex-reveal", "icons/external-link.svg", "Show in Finder").on_click(cx.listener(
                            move |_, _, _, cx| {
                                if let Some(r) = &root2 {
                                    cx.reveal_path(r);
                                }
                            },
                        )))
                    })
                    .child(
                        icon_button("ex-collapse", "icons/chevrons-down-up.svg", "Collapse all folders")
                            .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                    )
                    .child(icon_button("ex-refresh", "icons/refresh-cw.svg", "Refresh").on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))),
            ))
            .child(div().px(px(8.)).pt(px(8.)).pb(px(4.)).child(
                Input::new(&self.search_input).small().cleanable(true).prefix(div().text_color(c(theme::FAINT)).child(ui::icon("icons/search.svg", 13.))),
            ))
            .when(searching && self.searching, |d| d.child(note("Searching…".into(), 0)))
            .child(list)
    }
}

/// Puts a path on the clipboard, as an item's "Copy path" does with its full path.
pub fn copy_path(path: &Path, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own #[test] macro would replace the standard one.
    use super::{create_entry, natural_cmp};

    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "File2", "file1", "a", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "file1", "File2", "file10"]);
    }

    #[test]
    fn creates_files_and_folders_inside_the_folder_only() {
        let dir = std::env::temp_dir().join(format!("tern-create-{}-{}", std::process::id(), crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = create_entry(&dir, "src/lib/new.rs", false).unwrap();
        assert!(file.is_file() && file == dir.join("src/lib/new.rs"));
        assert!(create_entry(&dir, "docs", true).unwrap().is_dir());
        assert_eq!(create_entry(&dir, "docs", false), Err("“docs” already exists.".to_string()));
        assert_eq!(create_entry(&dir, "../out.txt", false), Err("Use a name inside this folder.".to_string()));
        assert_eq!(create_entry(&dir, "/tmp/x", true), Err("Use a name inside this folder.".to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
