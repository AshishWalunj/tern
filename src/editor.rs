//! The editor pane: file tabs (edit and save), diffs of changed files, image previews.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::bindings::{self, Scope};
use crate::explorer::{DraggedPath, copy_path};
use crate::git::{DiffBase, FileStatus};
use crate::markdown::{Rendered, RenderedEvent, is_markdown};
use crate::paths;
use crate::theme::{self, c};
use crate::ui;

const MAX_TEXT: u64 = 10 * 1024 * 1024;
const IMAGE_EXT: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico"];

pub enum EditorEvent {
    /// Tabs opened, closed or switched: the workspace saves and lays out again.
    Changed,
    ActiveFile(Option<PathBuf>),
    /// Something to tell the user, that went wrong.
    Problem(String),
    /// A tab's menu asks for its file in the file browser.
    ShowInFiles(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
enum Notice {
    ChangedOnDisk,
    DeletedOnDisk,
}

enum Body {
    Text {
        state: Entity<EditorState>,
        saved: String,
        dirty: bool,
        is_new: bool,
        /// A Markdown file shown formatted, instead of its source.
        rendered: Option<(Entity<Rendered>, Subscription)>,
        _sub: Subscription,
    },
    /// The picture goes from memory with its tab: GPUI's own cache keeps every image ever shown.
    Image(Entity<RetainAllImageCache>),
    Message(String),
    /// Changes to a file (`base` says which), or (`commit`: short hash and subject) made by a
    /// commit. `patch` is the diff on display, to tell when it changes.
    Diff {
        state: Entity<DiffState>,
        base: DiffBase,
        root: PathBuf,
        file: FileStatus,
        commit: Option<(String, String)>,
        patch: String,
    },
}

/// Tells a tab from all others while it is open, in any editor. Its path can't: one file has two tabs
/// when two projects with different unsaved edits to it are joined (see `EditorArea::adopt`).
#[derive(Clone, Copy, PartialEq)]
struct TabId(u64);

impl TabId {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        TabId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

struct Tab {
    id: TabId,
    path: PathBuf,
    /// A text file with no name yet: `path` is only its name ("Untitled-1") until it is saved
    /// somewhere.
    untitled: bool,
    /// Only being looked at, its name in italic: the next file clicked takes its place. One tab of
    /// an editor at most, since only `EditorArea::open_tab` makes one and it replaces the last.
    preview: bool,
    body: Body,
    /// When the file on disk last changed, as last read. For a diff, only whether there is a file:
    /// None once it is deleted.
    mtime: Option<SystemTime>,
    notice: Option<Notice>,
    /// A disk version you chose to ignore with "Keep mine".
    dismissed: Option<SystemTime>,
    error: Option<String>,
}

impl Tab {
    /// What the tab shows: a file, or which of its diffs. To find one tab again, use its `id`.
    fn key(&self) -> String {
        match &self.body {
            Body::Diff { commit: Some((hash, _)), .. } => format!("diff:{}:{}", hash, self.path.display()),
            Body::Diff { base, .. } => format!("diff:{:?}:{}", base, self.path.display()),
            _ => self.path.display().to_string(),
        }
    }

    fn is_dirty(&self) -> bool {
        matches!(self.body, Body::Text { dirty: true, .. })
    }

    /// Its text is not the saved one, even when no edit was reported: text still being composed (an
    /// accent, Japanese) is reported only once it is done.
    fn is_edited(&self, cx: &App) -> bool {
        matches!(&self.body, Body::Text { state, saved, .. } if *state.read(cx).text() != saved.as_str())
    }

    /// Whether the tab stands for a file whose path is of use: not an untitled one's, nor that of a
    /// deleted file a diff is about.
    fn has_path(&self) -> bool {
        !self.untitled && (self.mtime.is_some() || !matches!(self.body, Body::Diff { .. }))
    }
}

pub struct EditorArea {
    tabs: Vec<Tab>,
    active: Option<usize>,
    focus: FocusHandle,
    /// The project's folder, where Save asks to put an untitled file.
    folder: Option<PathBuf>,
    /// The folders beside the editor: the project's, or each of a workspace's projects'.
    folders: Vec<PathBuf>,
}

impl EventEmitter<EditorEvent> for EditorArea {}

/// Tabs on their way from one project's editor to another's (see `EditorArea::take_tabs`).
pub struct Moved(Vec<Tab>);

/// Keep a text tab's unsaved mark up to date as it is edited.
fn watch_edits(state: &Entity<EditorState>, cx: &mut Context<EditorArea>) -> Subscription {
    cx.subscribe(state, |this, state, event: &InputEvent, cx| {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let now = state.read(cx).text().to_string();
        let Some(ix) = this.tabs.iter().position(|t| matches!(&t.body, Body::Text { state: s, .. } if *s == state)) else { return };
        this.keep(ix, cx);
        if let Some(Body::Text { saved, dirty, .. }) = this.tabs.get_mut(ix).map(|t| &mut t.body) {
            let d = now != *saved;
            if d != *dirty {
                *dirty = d;
                cx.notify();
            }
        }
    })
}

/// Open what is clicked in a formatted Markdown file.
fn watch_links(view: &Entity<Rendered>, window: &Window, cx: &mut Context<EditorArea>) -> Subscription {
    cx.subscribe_in(view, window, |this, _, event: &RenderedEvent, window, cx| match event {
        RenderedEvent::OpenFile(path) => this.open(path.clone(), None, true, window, cx),
        RenderedEvent::Problem(text) => cx.emit(EditorEvent::Problem(text.clone())),
    })
}

/// A picture, by its name.
pub fn is_image(path: &Path) -> bool {
    path.extension().is_some_and(|e| IMAGE_EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok())
}

/// Syntax colouring for a file, from the grammars built in (see Cargo.toml).
fn language_for(path: &Path) -> &'static str {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if matches!(name.as_str(), ".zshrc" | ".bashrc" | ".zprofile" | ".bash_profile" | ".profile" | ".zshenv") {
        return "bash";
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "json" | "jsonc" => "json",
        "py" | "pyi" => "python",
        "go" => "go",
        "sh" | "bash" | "zsh" => "bash",
        "css" | "scss" | "less" => "css",
        "html" | "htm" | "vue" | "svelte" => "html",
        "md" | "mdx" | "markdown" => "markdown",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        _ => "text",
    }
}

/// Long lines wrap in prose (Markdown and plain text) and stay on one line in code.
fn wraps(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()), Some("md" | "mdx" | "markdown" | "txt"))
}

enum Loaded {
    Text(String),
    Image,
    Message(String),
    Missing,
}

fn load(path: &Path) -> Loaded {
    let Ok(meta) = std::fs::metadata(path) else { return Loaded::Missing };
    if !meta.is_file() {
        return Loaded::Missing;
    }
    if is_image(path) {
        return Loaded::Image;
    }
    if meta.len() > MAX_TEXT {
        return Loaded::Message(format!("This file is {}. Tern opens text files up to 10 MB.", size_label(meta.len())));
    }
    let Ok(bytes) = std::fs::read(path) else { return Loaded::Message("Tern can't read this file.".into()) };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Loaded::Message("This file is not text, so Tern cannot show it.".into());
    }
    match String::from_utf8(bytes) {
        Ok(text) => Loaded::Text(text),
        // Editing and saving a file in another encoding as UTF-8 would damage it.
        Err(_) => {
            Loaded::Message("This file uses a text encoding other than UTF-8. Tern only opens UTF-8 files, so saving can never change its encoding.".into())
        }
    }
}

fn size_label(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} bytes"),
        n if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.),
        n => format!("{:.1} MB", n as f64 / 1024. / 1024.),
    }
}

impl EditorArea {
    pub fn new(cx: &mut Context<Self>) -> Self {
        EditorArea { tabs: vec![], active: None, focus: cx.focus_handle(), folder: None, folders: vec![] }
    }

    pub fn set_folders(&mut self, folder: PathBuf, folders: &[PathBuf]) {
        self.folder = Some(folder);
        if self.folders != folders {
            self.folders = folders.to_vec();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Where a tab is now; None once it is closed.
    fn place_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// The files to reopen next time: untitled ones are not on disk, so they are left out.
    pub fn open_files(&self) -> Vec<PathBuf> {
        self.tabs.iter().filter(|t| !matches!(t.body, Body::Diff { .. }) && !t.untitled).map(|t| t.path.clone()).collect()
    }

    pub fn active_file(&self) -> Option<PathBuf> {
        self.active.and_then(|i| self.tabs.get(i)).filter(|t| !matches!(t.body, Body::Diff { .. }) && !t.untitled).map(|t| t.path.clone())
    }

    pub fn preview_file(&self) -> Option<PathBuf> {
        self.tabs.iter().find(|t| t.preview).map(|t| t.path.clone())
    }

    pub fn tab_names(&self) -> Vec<String> {
        self.tabs
            .iter()
            .map(|t| match &t.body {
                Body::Diff { .. } => format!("diff:{}", paths::file_name(&t.path)),
                _ => paths::file_name(&t.path),
            })
            .collect()
    }

    pub fn active_text(&self, cx: &App) -> Option<String> {
        match self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.body) {
            Some(Body::Text { state, .. }) => Some(state.read(cx).text().to_string()),
            _ => None,
        }
    }

    /// The line and column the cursor is at in the active file, counted from 1 (tests).
    pub fn active_cursor(&self, cx: &App) -> Option<[u32; 2]> {
        match self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.body) {
            Some(Body::Text { state, .. }) => Some(state.read(cx).cursor_position()).map(|p| [p.line + 1, p.character + 1]),
            _ => None,
        }
    }

    /// The diff on display, when the active tab is a diff (tests).
    pub fn active_patch(&self) -> Option<String> {
        match self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.body) {
            Some(Body::Diff { patch, .. }) => Some(patch.clone()),
            _ => None,
        }
    }

    pub fn active_dirty(&self) -> bool {
        self.active.and_then(|i| self.tabs.get(i)).is_some_and(|t| t.is_dirty())
    }

    /// Replace the active file's text, as an edit (tests).
    pub fn set_active_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        if let Some(Body::Text { state, saved, dirty, .. }) = self.tabs.get_mut(ix).map(|t| &mut t.body) {
            *dirty = text != *saved;
            let state = state.clone();
            state.update(cx, |s, cx| s.set_value(text, window, cx));
            self.keep(ix, cx);
            cx.notify();
        }
    }

    pub fn dirty_names(&self) -> Vec<String> {
        self.tabs.iter().filter(|t| t.is_dirty()).map(|t| paths::file_name(&t.path)).collect()
    }

    /// Reopen saved tabs, skipping files that no longer exist. `preview` is the one that was the
    /// preview, for an editor with no tabs yet: files joining others come as normal tabs.
    pub fn restore(&mut self, files: &[PathBuf], active: Option<&PathBuf>, preview: Option<&PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for f in files {
            if f.is_file() {
                self.open_tab(f.clone(), preview == Some(f), None, false, window, cx);
            }
        }
        if let Some(i) = active.and_then(|a| self.tabs.iter().position(|t| &t.path == a)) {
            self.active = Some(i);
        }
        self.changed(cx);
    }

    /// Open a file in a normal tab, which stays until it is closed. The preview becomes one when it
    /// is that file's.
    pub fn open(&mut self, path: PathBuf, line: Option<(u32, u32)>, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(path, false, line, focus, window, cx);
    }

    /// Show a file in the preview tab, in place of the one there, so looking through a folder keeps
    /// one file in memory. A file that has a tab already is shown in that one, which stays as it is.
    pub fn preview(&mut self, path: PathBuf, line: Option<(u32, u32)>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(path, true, line, true, window, cx);
    }

    fn open_tab(&mut self, path: PathBuf, preview: bool, line: Option<(u32, u32)>, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ix = match self.tabs.iter().position(|t| t.path == path && !t.untitled && !matches!(t.body, Body::Diff { .. })) {
            Some(ix) => {
                self.tabs[ix].preview &= preview;
                ix
            }
            None => {
                let body = match load(&path) {
                    Loaded::Text(text) => self.text_body(&path, text, false, wraps(&path), window, cx),
                    Loaded::Missing => self.text_body(&path, String::new(), true, wraps(&path), window, cx),
                    Loaded::Image => Body::Image(RetainAllImageCache::new(cx)),
                    Loaded::Message(m) => Body::Message(m),
                };
                let tab = Tab { id: TabId::new(), mtime: mtime(&path), path, untitled: false, preview, body, notice: None, dismissed: None, error: None };
                if let Some(t) = self.tabs.iter_mut().find(|t| t.preview && t.is_edited(cx)) {
                    t.preview = false;
                }
                match self.tabs.iter().position(|t| preview && t.preview) {
                    Some(at) => {
                        self.tabs[at] = tab;
                        at
                    }
                    None => {
                        let at = self.active.map(|a| a + 1).unwrap_or(self.tabs.len()).min(self.tabs.len());
                        self.tabs.insert(at, tab);
                        at
                    }
                }
            }
        };
        self.active = Some(ix);
        if let Some(Body::Text { state, rendered, .. }) = self.tabs.get_mut(ix).map(|t| &mut t.body) {
            if let Some((line, column)) = line {
                // A line is a place in the source.
                *rendered = None;
                let state = state.clone();
                let pos = Position::new(line.saturating_sub(1), column.saturating_sub(1));
                state.update(cx, |s, cx| s.set_cursor_position(pos, window, cx));
            }
            if focus {
                self.focus_text(ix, window, cx);
            }
        }
        self.changed(cx);
    }

    fn text_body(&mut self, path: &Path, text: String, is_new: bool, wrap: bool, window: &mut Window, cx: &mut Context<Self>) -> Body {
        let language = language_for(path);
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).line_number(true).soft_wrap(wrap).default_value(text.clone()));
        let sub = watch_edits(&state, cx);
        Body::Text { state, saved: text, dirty: false, is_new, rendered: None, _sub: sub }
    }

    /// A name for a new untitled file that no open tab has: Untitled-1, Untitled-2…
    fn untitled_name(&self) -> PathBuf {
        let taken = |n: usize| self.tabs.iter().any(|t| t.path == Path::new(&format!("Untitled-{n}")));
        PathBuf::from(format!("Untitled-{}", (1..).find(|n| !taken(*n)).unwrap_or(1)))
    }

    /// Open an empty text file with no name yet, to paste into and read. Save (⌘S) asks where to
    /// put it; closing it with text in it asks whether to save it first.
    pub fn new_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.untitled_name();
        let body = self.text_body(&path, String::new(), true, true, window, cx);
        let tab = Tab { id: TabId::new(), mtime: None, path, untitled: true, preview: false, body, notice: None, dismissed: None, error: None };
        let at = self.active.map(|a| a + 1).unwrap_or(self.tabs.len()).min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.activate(at, window, cx);
    }

    /// Ask where to save an untitled file, then save it there (and close it, when `close`).
    fn save_as(&mut self, ix: usize, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let key = tab.path.clone();
        let dir = self.folder.clone().filter(|d| d.is_dir()).unwrap_or_else(paths::home);
        let picked = cx.prompt_for_new_path(&dir, Some(&format!("{}.txt", key.display())));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(ix) = this.tabs.iter().position(|t| t.untitled && t.path == key) {
                    this.save_to(ix, path, close, false, window, cx);
                }
            });
        })
        .detach();
    }

    /// Write an untitled file's text to `path`; from then on the tab is that file, and another tab of it
    /// closes. Unless `force`, it asks first when that one has unsaved changes.
    fn save_to(&mut self, ix: usize, path: PathBuf, close: bool, force: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Body::Text { state, .. }) = self.tabs.get(ix).map(|t| &t.body) else { return false };
        let other = self.tabs.iter().position(|t| t.path == path && !matches!(t.body, Body::Diff { .. }));
        if !close && !force && other.is_some_and(|other| self.tabs[other].is_edited(cx)) {
            let message = format!("{} has unsaved changes in another tab.", paths::file_name(&path));
            let answer = window.prompt(PromptLevel::Warning, &message, Some("Replace the file and lose those changes?"), &["Replace", "Cancel"], cx);
            let key = self.tabs[ix].path.clone();
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(ix) = this.tabs.iter().position(|t| t.untitled && t.path == key) {
                            this.save_to(ix, path, false, true, window, cx);
                        }
                    });
                }
            })
            .detach();
            return false;
        }
        let text = state.read(cx).text().to_string();
        if let Err(e) = std::fs::write(&path, &text) {
            self.tabs[ix].error = Some(format!("Could not save: {e}"));
            cx.notify();
            return false;
        }
        if close {
            self.remove(ix, cx);
            return true;
        }
        // The file it replaced may be open in another tab: this one shows it now.
        let mut ix = ix;
        if let Some(other) = other {
            self.tabs.remove(other);
            if other < ix {
                ix -= 1;
            }
        }
        // Made again from the saved text, so it is coloured for its new name.
        let body = self.text_body(&path, text, false, wraps(&path), window, cx);
        let tab = &mut self.tabs[ix];
        tab.body = body;
        tab.mtime = mtime(&path);
        tab.path = path;
        tab.untitled = false;
        tab.notice = None;
        tab.error = None;
        self.activate(ix, window, cx);
        true
    }

    /// Save the active untitled file to `path` without asking where (tests).
    pub fn save_active_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.active.filter(|&i| self.tabs.get(i).is_some_and(|t| t.untitled)) {
            Some(ix) => self.save_to(ix, path, false, false, window, cx),
            None => false,
        }
    }

    /// Take the tabs out, to move them to another project's editor: all of them, or only those
    /// with unsaved changes (the others close). They arrive as normal tabs: the editor they go to
    /// may have a preview of its own.
    pub fn take_tabs(&mut self, unsaved_only: bool, cx: &mut Context<Self>) -> Moved {
        let tabs = std::mem::take(&mut self.tabs);
        self.active = None;
        self.changed(cx);
        Moved(tabs.into_iter().filter(|t| !unsaved_only || t.is_dirty()).map(|t| Tab { preview: false, ..t }).collect())
    }

    /// Open tabs taken from another project's editor, after the ones open here. A file already open
    /// here stays as it is, unless only the incoming tab has unsaved changes.
    pub fn adopt(&mut self, moved: Moved, window: &Window, cx: &mut Context<Self>) {
        if moved.0.is_empty() {
            return;
        }
        for mut tab in moved.0 {
            if let Body::Text { state, rendered, _sub, .. } = &mut tab.body {
                *_sub = watch_edits(state, cx);
                if let Some((view, links)) = rendered {
                    *links = watch_links(view, window, cx);
                }
            }
            // Untitled files are numbered per editor: one arriving takes a number free here.
            if tab.untitled && self.tabs.iter().any(|t| t.path == tab.path) {
                tab.path = self.untitled_name();
            }
            match self.tabs.iter().position(|t| t.key() == tab.key()) {
                Some(ix) if tab.is_dirty() && !self.tabs[ix].is_dirty() => self.tabs[ix] = tab,
                Some(ix) if !tab.is_dirty() => self.tabs[ix].preview = false,
                _ => self.tabs.push(tab),
            }
        }
        if self.active.is_none() {
            self.active = self.tabs.len().checked_sub(1);
        }
        self.changed(cx);
    }

    pub fn open_diff(&mut self, root: PathBuf, file: FileStatus, base: DiffBase, cx: &mut Context<Self>) {
        let patch = crate::git::diff(&root, &file, base).unwrap_or_default();
        self.show_diff(root, file, base, None, patch, cx);
    }

    /// Read the open diffs of changed files again, and show the ones that changed. A diff whose
    /// file has no changes left stays open, empty, until closed.
    pub fn refresh_diffs(&mut self, cx: &mut Context<Self>) {
        for tab in self.tabs.iter_mut().filter(|t| matches!(t.body, Body::Diff { .. })) {
            tab.mtime = mtime(&tab.path);
        }
        let jobs: Vec<(String, PathBuf, FileStatus, DiffBase)> = self
            .tabs
            .iter()
            .filter_map(|t| match &t.body {
                Body::Diff { commit: None, root, file, base, .. } => Some((t.key(), root.clone(), file.clone(), *base)),
                _ => None,
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let task = cx.background_spawn(async move {
            jobs.into_iter().map(|(key, root, file, base)| (key, crate::git::diff(&root, &file, base).unwrap_or_default())).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let patches = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut changed = false;
                for (key, new) in patches {
                    let Some(tab) = this.tabs.iter_mut().find(|t| t.key() == key) else { continue };
                    if let Body::Diff { state, patch, .. } = &mut tab.body
                        && *patch != new
                    {
                        let files = DiffFile::parse(&new).unwrap_or_default();
                        *state = cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split));
                        *patch = new;
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What `commit` changed in `file`, compared with the commit's first parent.
    pub fn open_commit_diff(&mut self, root: PathBuf, commit: &crate::git::Commit, file: FileStatus, cx: &mut Context<Self>) {
        let patch = crate::git::commit_diff(&root, &commit.hash, commit.parents.first().map(String::as_str), &file).unwrap_or_default();
        let info = (commit.hash[..commit.hash.len().min(7)].to_string(), commit.subject.clone());
        self.show_diff(root, file, DiffBase::Unstaged, Some(info), patch, cx);
    }

    fn show_diff(&mut self, root: PathBuf, file: FileStatus, base: DiffBase, commit: Option<(String, String)>, patch: String, cx: &mut Context<Self>) {
        let path = root.join(&file.path);
        let key = match &commit {
            Some((hash, _)) => format!("diff:{}:{}", hash, path.display()),
            None => format!("diff:{:?}:{}", base, path.display()),
        };
        let files = DiffFile::parse(&patch).unwrap_or_default();
        let state = cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split));
        let ix = match self.tabs.iter().position(|t| t.key() == key) {
            Some(ix) => {
                // Opening it again shows the latest changes.
                self.tabs[ix].mtime = mtime(&path);
                self.tabs[ix].body = Body::Diff { state, base, root, file, commit, patch };
                ix
            }
            None => {
                let tab = Tab {
                    id: TabId::new(),
                    mtime: mtime(&path),
                    path,
                    untitled: false,
                    preview: false,
                    body: Body::Diff { state, base, root, file, commit, patch },
                    notice: None,
                    dismissed: None,
                    error: None,
                };
                let at = self.active.map(|a| a + 1).unwrap_or(self.tabs.len()).min(self.tabs.len());
                self.tabs.insert(at, tab);
                at
            }
        };
        self.active = Some(ix);
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Changed);
        cx.emit(EditorEvent::ActiveFile(self.active_file()));
        cx.notify();
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(ix);
        self.focus_text(ix, window, cx);
        self.changed(cx);
    }

    /// Make the preview a normal tab, in its place.
    fn keep(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.tabs.get_mut(ix).is_some_and(|t| std::mem::take(&mut t.preview)) {
            self.changed(cx);
        }
    }

    /// Put the keyboard in a text tab: in its source, or in what is shown in its place.
    fn focus_text(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match self.tabs.get(ix).map(|t| &t.body) {
            Some(Body::Text { rendered: Some((view, _)), .. }) => view.focus_handle(cx),
            Some(Body::Text { state, .. }) => state.focus_handle(cx),
            _ => return,
        };
        window.focus(&handle, cx);
    }

    // ---------- Markdown shown formatted ----------

    /// The editor is no longer on screen, with its project or behind the Settings page.
    pub fn hide(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_rendered(None, window, cx);
    }

    /// Free the pictures of every formatted file but the one on screen.
    fn hide_rendered(&self, shown: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        for (ix, tab) in self.tabs.iter().enumerate() {
            if let Body::Text { rendered: Some((view, _)), .. } = &tab.body
                && shown != Some(ix)
            {
                view.update(cx, |view, cx| view.hide(window, cx));
            }
        }
    }

    /// Whether the active tab shows its file formatted; None when that isn't a Markdown file.
    pub fn is_rendered(&self) -> Option<bool> {
        let tab = self.active.and_then(|i| self.tabs.get(i))?;
        match &tab.body {
            Body::Text { rendered, .. } if is_markdown(&tab.path) => Some(rendered.is_some()),
            _ => None,
        }
    }

    /// Show the active Markdown file formatted, or its source again. The source's editor stays
    /// either way, with its unsaved edits.
    pub fn toggle_rendered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active.filter(|_| self.is_rendered().is_some()) else { return };
        let tab = &mut self.tabs[ix];
        let Body::Text { state, rendered, .. } = &mut tab.body else { return };
        *rendered = match rendered {
            Some(_) => None,
            None => {
                let folder = tab.path.parent().map(Path::to_path_buf).unwrap_or_default();
                let view = cx.new(|cx| Rendered::new(state.clone(), folder, cx));
                let links = watch_links(&view, window, cx);
                Some((view, links))
            }
        };
        self.focus_text(ix, window, cx);
        cx.notify();
    }

    /// What the active tab's formatted file shows (tests).
    pub fn test_rendered(&self, cx: &App) -> Option<serde_json::Value> {
        match self.active.and_then(|i| self.tabs.get(i)).map(|t| &t.body) {
            Some(Body::Text { rendered: Some((view, _)), .. }) => Some(view.read(cx).test_state(cx)),
            _ => None,
        }
    }

    // ---------- closing and saving ----------

    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.close(ix, window, cx);
        }
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        if tab.is_dirty() {
            let name = paths::file_name(&tab.path);
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("Save changes to {name}?"),
                Some("Your changes will be lost if you close without saving."),
                &["Save", "Don't save", "Cancel"],
                cx,
            );
            let id = tab.id;
            cx.spawn_in(window, async move |this, cx| {
                let Ok(choice) = answer.await else { return };
                let _ = this.update_in(cx, |this, window, cx| {
                    let Some(ix) = this.place_of(id) else { return };
                    match choice {
                        0 if this.tabs[ix].untitled => this.save_as(ix, true, window, cx),
                        0 => {
                            if this.save(ix, false, window, cx) {
                                this.remove(ix, cx);
                            }
                        }
                        1 => this.remove(ix, cx),
                        _ => {}
                    }
                });
            })
            .detach();
            return;
        }
        self.remove(ix, cx);
    }

    fn remove(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => Some(ix.min(self.tabs.len() - 1)),
            other => other,
        };
        self.changed(cx);
    }

    pub fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.active {
            self.save(ix, false, window, cx);
        }
    }

    /// Write a text tab to disk. Unless `force`, a file changed (or created) by another program
    /// since it was opened is not overwritten without asking.
    fn save(&mut self, ix: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.tabs.get(ix).is_some_and(|t| t.untitled) {
            self.save_as(ix, false, window, cx);
            return false;
        }
        self.keep(ix, cx);
        let Some(tab) = self.tabs.get_mut(ix) else { return false };
        let Body::Text { state, saved, dirty, is_new, .. } = &mut tab.body else { return false };
        if !*dirty && !*is_new && tab.notice.is_none() && !force {
            return true; // unchanged: nothing to write
        }
        let text = state.read(cx).text().to_string();
        let disk = mtime(&tab.path);
        let conflict = if *is_new { disk.is_some() } else { disk.is_some() && disk != tab.mtime };
        if conflict && !force {
            let name = paths::file_name(&tab.path);
            let (message, detail) = if *is_new {
                (format!("{name} already exists."), "Another program created this file after you opened it here. Replace it with your version?")
            } else {
                (format!("{name} changed on disk."), "Another program changed this file after you opened it. Replace it with your version?")
            };
            let answer = window.prompt(PromptLevel::Warning, &message, Some(detail), &["Replace", "Cancel"], cx);
            let id = tab.id;
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(ix) = this.place_of(id) {
                            this.save(ix, true, window, cx);
                        }
                    });
                }
            })
            .detach();
            return false;
        }
        match std::fs::write(&tab.path, &text) {
            Ok(()) => {
                *saved = text;
                *dirty = false;
                *is_new = false;
                tab.mtime = mtime(&tab.path);
                tab.notice = None;
                tab.error = None;
                cx.notify();
                true
            }
            Err(e) => {
                tab.error = Some(format!("Could not save: {e}"));
                cx.notify();
                false
            }
        }
    }

    /// Pick up changes other programs made to open files: reload clean tabs, flag edited ones.
    pub fn check_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        for tab in &mut self.tabs {
            let Body::Text { state, saved, dirty, is_new, .. } = &mut tab.body else { continue };
            if *is_new {
                continue;
            }
            let disk = mtime(&tab.path);
            match disk {
                None => {
                    if tab.notice != Some(Notice::DeletedOnDisk) {
                        tab.notice = Some(Notice::DeletedOnDisk);
                        changed = true;
                    }
                }
                Some(t) if Some(t) != tab.mtime && Some(t) != tab.dismissed && tab.notice != Some(Notice::ChangedOnDisk) => {
                    if *dirty {
                        tab.notice = Some(Notice::ChangedOnDisk);
                    } else if let Loaded::Text(text) = load(&tab.path) {
                        if text != *saved {
                            let value = text.clone();
                            state.update(cx, |s, cx| s.set_value(value, window, cx));
                            *saved = text;
                        }
                        tab.mtime = Some(t);
                        tab.notice = None;
                    }
                    changed = true;
                }
                Some(t) if Some(t) == tab.mtime && tab.notice == Some(Notice::DeletedOnDisk) => {
                    tab.notice = None;
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn reload(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ix) else { return };
        if let (Body::Text { state, saved, dirty, .. }, Loaded::Text(text)) = (&mut tab.body, load(&tab.path)) {
            let value = text.clone();
            state.update(cx, |s, cx| s.set_value(value, window, cx));
            *saved = text;
            *dirty = false;
            tab.mtime = mtime(&tab.path);
            tab.notice = None;
        }
        cx.notify();
    }

    fn keep_mine(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(ix) {
            tab.dismissed = mtime(&tab.path);
            tab.notice = None;
        }
        cx.notify();
    }

    // ---------- drawing ----------

    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let names: Vec<String> = self.tabs.iter().map(|t| paths::file_name(&t.path)).collect();
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .h(px(36.))
            .overflow_x_scroll()
            .bg(c(theme::RAIL))
            .border_b_1()
            .border_color(c(theme::LINE))
            .children(self.tabs.iter().enumerate().map(|(ix, tab)| {
                let active = self.active == Some(ix);
                let name = names[ix].clone();
                let dup = names.iter().filter(|n| **n == name).count() > 1;
                let kind = match &tab.body {
                    Body::Diff { commit: Some((short, _)), .. } => Some(short.clone()),
                    Body::Diff { base: DiffBase::Staged, .. } => Some("staged".to_string()),
                    Body::Diff { .. } => Some("changes".to_string()),
                    _ if dup => tab.path.parent().map(paths::file_name),
                    _ => None,
                };
                let dirty = tab.is_dirty();
                div()
                    .id(("tab", ix))
                    .group("tab")
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .max_w(px(240.))
                    .pl(px(13.))
                    .pr(px(6.))
                    .border_r_1()
                    .border_color(c(theme::LINE))
                    .text_size(px(12.5))
                    .text_color(if active { c(theme::TEXT) } else { c(theme::MUTED) })
                    .when(active, |d| d.bg(c(theme::BG)).child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(c(theme::AMBER))))
                    .hover(|s| s.text_color(c(theme::TEXT)))
                    .tooltip(ui::tooltip(paths::tildify(&tab.path, &paths::home())))
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        this.activate(ix, window, cx);
                        if e.click_count() >= 2 {
                            this.keep(ix, cx);
                        }
                    }))
                    .capture_any_mouse_down(cx.listener(move |this, e, window, cx| {
                        if bindings::closes_tab(e, Scope::EditorTabs, cx) {
                            cx.stop_propagation();
                            this.close(ix, window, cx);
                        }
                    }))
                    .child(div().truncate().when(tab.preview, |d| d.italic()).child(name))
                    .when_some(kind, |d, k| d.child(div().text_size(px(11.)).text_color(c(theme::FAINT)).child(k)))
                    .child(
                        div()
                            .id(("tab-close", ix))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .hover(|s| s.bg(c(theme::LINE_STRONG)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(ix, window, cx);
                            }))
                            .child(if dirty {
                                div().size(px(8.)).rounded_full().bg(c(theme::TEXT)).into_any_element()
                            } else {
                                ui::icon("icons/close.svg", 13.)
                                    .invisible()
                                    .when(active, |s| s.visible())
                                    .group_hover("tab", |s| s.visible())
                                    .into_any_element()
                            }),
                    )
                    .when(tab.has_path(), |d| {
                        d.on_drag(DraggedPath(tab.path.clone()), |p, at, _, cx| cx.new(|_| ui::DragLabel::new(paths::file_name(&p.0), at)))
                    })
                    .context_menu(tab_menu(cx.weak_entity(), ix))
            }))
            .into_any_element()
    }

    fn render_bar(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.tabs[ix];
        let path = paths::tildify(&tab.path, &paths::home());
        let mut actions = div().flex().items_center().gap(px(4.)).ml_auto().flex_none();
        let notice: Option<(String, bool)> = match (&tab.body, tab.notice, &tab.error) {
            (_, _, Some(e)) => Some((e.clone(), true)),
            (Body::Diff { commit: Some((short, subject)), .. }, _, _) => Some((format!("Commit {short}: {subject}"), false)),
            (Body::Diff { base, .. }, _, _) => Some((
                match base {
                    DiffBase::Staged => "Staged changes, compared with the last commit",
                    DiffBase::Unstaged => "Unstaged changes, compared with the staged version",
                    DiffBase::All => "Changes since the last commit, staged or not",
                }
                .into(),
                false,
            )),
            (_, Some(Notice::ChangedOnDisk), _) => {
                actions = actions
                    .child(ui::small_button("reload", "Reload").on_click(cx.listener(move |this, _, window, cx| this.reload(ix, window, cx))))
                    .child(ui::small_button("keep", "Keep mine").on_click(cx.listener(move |this, _, _, cx| this.keep_mine(ix, cx))));
                Some(("Changed on disk.".into(), true))
            }
            (_, Some(Notice::DeletedOnDisk), _) => Some(("Deleted on disk. Save to keep it.".into(), true)),
            (Body::Text { .. }, _, _) if tab.untitled => {
                Some((format!("Not saved anywhere yet. {} to choose where.", bindings::tip("Save", "saveFile", cx)), false))
            }
            (Body::Text { is_new: true, .. }, _, _) => Some(("New file. Save to create it.".into(), false)),
            _ => None,
        };
        if let Body::Diff { root, file, .. } = &tab.body {
            let target = root.join(&file.path);
            if target.is_file() {
                actions = actions.child(
                    ui::small_button("open-file", "Open file")
                        .on_click(cx.listener(move |this, _, window, cx| this.open(target.clone(), None, true, window, cx))),
                );
            }
        }
        if let Some(rendered) = self.is_rendered() {
            let (icon, label) = if rendered { ("icons/file-text.svg", "Show source") } else { ("icons/eye.svg", "Open preview") };
            actions = actions.child(ui::icon_button("rendered", icon, label).on_click(cx.listener(|this, _, window, cx| this.toggle_rendered(window, cx))));
        }
        if !tab.untitled {
            let reveal = tab.path.clone();
            actions = actions.child(ui::icon_button("reveal", "icons/external-link.svg", "Show in Finder").on_click(move |_, _, cx| cx.reveal_path(&reveal)));
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(30.))
            .pl(px(14.))
            .pr(px(6.))
            .border_b_1()
            .border_color(c(theme::LINE))
            .text_size(px(12.))
            .text_color(c(theme::MUTED))
            .child(div().min_w_0().truncate().child(path))
            .when_some(notice, |d, (text, warn)| {
                d.child(div().flex_1().min_w_0().truncate().text_color(if warn { c(theme::AMBER) } else { c(theme::FAINT) }).child(text))
            })
            .child(actions)
            .into_any_element()
    }

    fn render_body(&self, ix: usize) -> AnyElement {
        let tab = &self.tabs[ix];
        match &tab.body {
            Body::Text { rendered: Some((view, _)), .. } => view.clone().into_any_element(),
            Body::Text { state, .. } => Editor::new(state).bordered(false).h_full().into_any_element(),
            // Committed, staged away or reverted while the diff was open.
            Body::Diff { patch, commit: None, .. } if patch.trim().is_empty() => {
                div().size_full().flex().items_center().justify_center().text_color(c(theme::MUTED)).child("No changes left to show here.").into_any_element()
            }
            Body::Diff { state, .. } => Diff::new(state).into_any_element(),
            Body::Image(cache) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(img(tab.path.clone()).image_cache(cache).max_w_full().max_h_full().object_fit(ObjectFit::Contain))
                .into_any_element(),
            Body::Message(msg) => {
                let path = tab.path.clone();
                let path2 = tab.path.clone();
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(420.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(16.))
                            .text_color(c(theme::MUTED))
                            .child(div().text_center().child(msg.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(ui::text_button("open-default", "Open with default app").on_click(move |_, _, cx| cx.open_with_system(&path)))
                                    .child(ui::text_button("show-finder", "Show in Finder").on_click(move |_, _, cx| cx.reveal_path(&path2))),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Focusable for EditorArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for EditorArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ix) = self.active.filter(|i| *i < self.tabs.len()) else { return div().into_any_element() };
        // Here, because many things change which tab is on screen, and each draws it.
        self.hide_rendered(Some(ix), window, cx);
        // Commands act where the keyboard is: a mouse button over the editor puts it there, as a click does.
        let me = cx.weak_entity();
        let focus = move |window: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |this, cx| {
                if !this.contains_focus(window, cx) {
                    // A picture or a diff has no text to put it in.
                    window.focus(&this.focus, cx);
                    this.focus_text(ix, window, cx);
                }
            });
        };
        div()
            .key_context("Editor")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(c(theme::BG))
            .child(div().relative().flex_none().child(self.render_tabs(cx)).child(bindings::layer(Scope::EditorTabs, focus.clone())))
            .child(self.render_bar(ix, cx))
            .child(div().flex_1().min_h_0().relative().child(self.render_body(ix)).child(bindings::layer(Scope::Editor, focus)))
            .into_any_element()
    }
}

/// Seconds between checks for changes other programs made to open files.
pub const DISK_CHECK: Duration = Duration::from_secs(2);

/// What a tab's menu item does, given the tab's place now and its path.
type TabAction = fn(&mut EditorArea, usize, &Path, &mut Window, &mut Context<EditorArea>);

/// The menu of the tab at `ix`, made when it opens. Tabs may open and close while it is up, so its
/// items look the tab up by its id, and do nothing once it is closed.
fn tab_menu(editor: WeakEntity<EditorArea>, ix: usize) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    move |mut menu, _, cx| {
        let Some(view) = editor.upgrade() else { return menu };
        let ed = view.read(cx);
        let Some(tab) = ed.tabs.get(ix) else { return menu };
        let id = tab.id;
        let item = |label: &'static str, action: TabAction| {
            let editor = editor.clone();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let _ = editor.update(cx, |ed, cx| {
                    if let Some(ix) = ed.place_of(id) {
                        let path = ed.tabs[ix].path.clone();
                        action(ed, ix, &path, window, cx);
                    }
                });
            })
        };
        if tab.has_path() {
            let on_disk = tab.path.is_file();
            let in_project = paths::relative(&tab.path, &ed.folders).is_some();
            menu = menu
                .item(item("Show in Finder", |_, _, path, _, cx| cx.reveal_path(path)).disabled(!on_disk))
                .item(item("Show in Files", |_, _, path, _, cx| cx.emit(EditorEvent::ShowInFiles(path.to_path_buf()))).disabled(!on_disk || !in_project))
                .separator()
                .item(item("Copy path", |_, _, path, _, cx| copy_path(path, cx)))
                .item(
                    item("Copy relative path", |ed, _, path, _, cx| {
                        if let Some(rel) = paths::relative(path, &ed.folders) {
                            copy_path(rel, cx);
                        }
                    })
                    .disabled(!in_project),
                )
                .separator();
        }
        menu.item(item("Close tab", |ed, ix, _, window, cx| ed.close(ix, window, cx)))
    }
}
