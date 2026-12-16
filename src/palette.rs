//! The command palette (⇧⌘P) and quick open (⌘P), shown over the window: a search field over a list.
//! ↑ ↓ move, Enter picks, Escape or a click outside closes. The palette lists what the menus and
//! shortcuts do, Format document first. Quick open finds the project's files by name and the
//! window's terminals, marked apart; it reads the file names once, when it opens.

use std::path::{Path, PathBuf};

use gpui_kit::base::actions::Cancel;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{Icon, IndexPath, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ClearTerminal;
use crate::actions::*;
use crate::theme::{self, c};

/// File names read for quick open at most; a bigger folder (a home folder) is cut there.
const MAX_FILES: usize = 50_000;
/// Files quick open lists at most.
const MAX_RESULTS: usize = 60;

pub enum PaletteEvent {
    Close,
    OpenFile(PathBuf),
    /// A terminal, by id.
    Terminal(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Commands,
    Open,
}

/// A terminal quick open can switch to.
#[derive(Clone)]
pub struct TerminalEntry {
    pub id: String,
    pub name: String,
    /// Its folder, shortened for display.
    pub folder: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Terminal(usize),
    File(usize),
}

/// A command: its name, other words it is found by, its icon and what it does.
struct Cmd {
    label: &'static str,
    keywords: &'static [&'static str],
    icon: &'static str,
    action: fn() -> Box<dyn Action>,
}

/// Everything the palette lists, in order. A command added here shows its shortcut by itself.
/// `rendered`: whether the open Markdown file is shown formatted; None when no such file is open.
fn commands(rendered: Option<bool>) -> Vec<Cmd> {
    let cmd = |label, keywords, icon, action| Cmd { label, keywords, icon, action };
    let mut list = vec![
        cmd("Format document", &["beautify", "prettier", "rustfmt", "tidy"], "icons/wand-sparkles.svg", || Box::new(FormatDocument)),
        cmd("Go to file or terminal…", &["open", "find", "quick", "search"], "icons/search.svg", || Box::new(QuickOpen)),
        cmd("New terminal", &["tab", "shell"], "icons/terminal.svg", || Box::new(NewTerminal)),
        cmd("New terminal in folder…", &["tab", "shell"], "icons/terminal.svg", || Box::new(NewTerminalInFolder)),
        cmd("New project…", &["folder", "add"], "icons/folder-plus.svg", || Box::new(NewProject)),
        cmd("New text file", &["untitled", "paste"], "icons/file-plus.svg", || Box::new(NewTextFile)),
        cmd("Save file", &["write"], "icons/file.svg", || Box::new(SaveFile)),
        cmd("Close tab", &[], "icons/close.svg", || Box::new(CloseTab)),
        cmd("Sidebar", &["projects", "terminals", "list", "collapse", "expand", "show", "hide"], "icons/panel-left.svg", || Box::new(ToggleSidebar)),
        cmd("Files", &["explorer", "tree", "browser", "show", "hide"], "icons/folder.svg", || Box::new(ToggleFiles)),
        cmd("Git status", &["changes", "commit", "diff", "show", "hide"], "icons/git-branch.svg", || Box::new(ToggleGit)),
        cmd("Focus terminal", &[], "icons/terminal.svg", || Box::new(FocusTerminal)),
        cmd("Clear terminal", &["reset"], "icons/terminal.svg", || Box::new(ClearTerminal)),
        cmd("Next terminal", &["tab", "switch"], "icons/terminal.svg", || Box::new(NextTerminal)),
        cmd("Previous terminal", &["tab", "switch"], "icons/terminal.svg", || Box::new(PrevTerminal)),
        cmd("Bigger text", &["font", "zoom", "size"], "icons/a-large-small.svg", || Box::new(FontBigger)),
        cmd("Smaller text", &["font", "zoom", "size"], "icons/a-large-small.svg", || Box::new(FontSmaller)),
        cmd("Default text size", &["font", "zoom", "reset"], "icons/a-large-small.svg", || Box::new(FontReset)),
        cmd("Settings", &["preferences", "theme", "font"], "icons/settings.svg", || Box::new(OpenSettings)),
        cmd("New window", &[], "icons/panel-left.svg", || Box::new(NewWindow)),
        cmd("Open folder…", &["workspace"], "icons/folder-open.svg", || Box::new(OpenFolder)),
        cmd("Check for updates", &["version", "upgrade"], "icons/download.svg", || Box::new(CheckForUpdates)),
    ];
    if let Some(rendered) = rendered {
        let (label, icon) = if rendered { ("Markdown: Show source", "icons/file-text.svg") } else { ("Markdown: Open preview", "icons/eye.svg") };
        list.insert(1, cmd(label, &["md", "formatted", "rendered"], icon, || Box::new(ToggleRendered)));
    }
    list
}

pub struct Palette {
    mode: Mode,
    state: Entity<CommandState>,
    focus: FocusHandle,
    root: PathBuf,
    terminals: Vec<TerminalEntry>,
    rendered: Option<bool>,
    /// The project's files, relative to `root` with forward slashes, sorted.
    files: Vec<String>,
    query: String,
    hits: Vec<Hit>,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(mode: Mode, root: PathBuf, terminals: Vec<TerminalEntry>, rendered: Option<bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let mut palette = Palette { mode, state, focus: cx.focus_handle(), root, terminals, rendered, files: vec![], query: String::new(), hits: vec![] };
        if mode == Mode::Open {
            palette.rank();
            palette.read_files(window, cx);
        }
        palette
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn focus_query(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Whether the keyboard is in the palette (so closing it should put focus back).
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn read_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        self.state.update(cx, |s, cx| s.set_loading(true, window, cx));
        let task = cx.background_spawn(async move { list_files(&root) });
        cx.spawn_in(window, async move |this, cx| {
            let files = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.files = files;
                this.rank();
                this.state.update(cx, |s, cx| s.set_loading(false, window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.rank();
        cx.notify();
    }

    fn rank(&mut self) {
        self.hits = rank(&self.query, &self.terminals, &self.files);
    }

    fn pick(&mut self, ix: IndexPath, cx: &mut Context<Self>) {
        match self.hits.get(ix.row) {
            Some(Hit::Terminal(i)) => cx.emit(PaletteEvent::Terminal(self.terminals[*i].id.clone())),
            Some(Hit::File(i)) => cx.emit(PaletteEvent::OpenFile(self.root.join(&self.files[*i]))),
            None => {}
        }
        cx.emit(PaletteEvent::Close);
    }

    /// A quick open row: an icon, the name, where it is, and "Terminal" for a terminal.
    fn hit_item(&self, hit: Hit) -> CommandItem {
        let (icon, name, detail, kind) = match hit {
            Hit::Terminal(i) => {
                let t = &self.terminals[i];
                ("icons/square-terminal.svg", t.name.clone(), t.folder.clone(), "Terminal")
            }
            Hit::File(i) => {
                let p = &self.files[i];
                let (dir, name) = p.rsplit_once('/').unwrap_or(("", p));
                ("icons/file.svg", name.to_string(), dir.to_string(), "")
            }
        };
        CommandItem::new().label(name.clone()).child(move |_, _| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(svg().path(icon).size(px(15.)).flex_none().text_color(c(theme::MUTED)))
                .child(div().flex_none().text_color(c(theme::TEXT)).child(name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(c(theme::FAINT)).child(detail.clone()))
                .when(!kind.is_empty(), |d| d.child(div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(kind)))
        })
    }

    // ---------- tests ----------

    pub fn test_set_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.set_query(query, window, cx));
    }

    /// What the palette lists for the query typed, as its rows read (for tests).
    pub fn test_state(&self, cx: &App) -> serde_json::Value {
        let state = self.state.read(cx);
        let query = state.query(cx).to_string();
        let items: Vec<String> = match self.mode {
            Mode::Commands => {
                let q = query.to_lowercase();
                commands(self.rendered)
                    .into_iter()
                    .filter(|c| c.label.to_lowercase().contains(&q) || c.keywords.iter().any(|k| k.contains(&q)))
                    .map(|c| c.label.to_string())
                    .collect()
            }
            Mode::Open => self
                .hits
                .iter()
                .map(|h| match h {
                    Hit::Terminal(i) => format!("terminal:{}", self.terminals[*i].name),
                    Hit::File(i) => self.files[*i].clone(),
                })
                .collect(),
        };
        let mode = if self.mode == Mode::Commands { "commands" } else { "open" };
        serde_json::json!({ "mode": mode, "query": query, "items": items, "selected": state.selected_index().map(|i| i.row), "files": self.files.len() })
    }
}

/// The files under `root` that git doesn't ignore (also outside a repository), relative and sorted.
fn list_files(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let walk = ignore::WalkBuilder::new(root).hidden(false).require_git(false).filter_entry(|e| e.file_name() != ".git").build();
    for entry in walk.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file())
            && let Ok(rel) = entry.path().strip_prefix(root)
        {
            out.push(rel.to_string_lossy().into_owned());
            if out.len() >= MAX_FILES {
                break;
            }
        }
    }
    out.sort();
    out
}

/// How well `query` matches `path`, or None. Higher is better: the file's name starting with the
/// query, then containing it, then the path containing it, then the query's letters in order in the
/// name, then in the path; a shorter path wins a tie. Spaces in the query are ignored, case too.
pub fn score(query: &str, path: &str) -> Option<i64> {
    let q: String = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some(0);
    }
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    let in_order = |hay: &str| {
        let mut chars = hay.chars();
        q.chars().all(|c| chars.any(|h| h == c))
    };
    let short = -(p.chars().count() as i64);
    let tier = if name.starts_with(&q) {
        5
    } else if name.contains(&q) {
        4
    } else if p.contains(&q) {
        3
    } else if in_order(name) {
        2
    } else if in_order(&p) {
        1
    } else {
        return None;
    };
    Some(tier * 10_000 + short)
}

/// What quick open lists for a query: matching terminals first, then the best files.
fn rank(query: &str, terminals: &[TerminalEntry], files: &[String]) -> Vec<Hit> {
    let mut terms: Vec<(i64, usize)> =
        terminals.iter().enumerate().filter_map(|(i, t)| score(query, &t.name).map(|s| s + 1).max(score(query, &t.folder)).map(|s| (s, i))).collect();
    terms.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut found: Vec<(i64, usize)> = files.iter().enumerate().filter_map(|(i, f)| score(query, f).map(|s| (s, i))).collect();
    // Files are sorted by path, so an equal score keeps that order.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.truncate(MAX_RESULTS);
    terms.into_iter().map(|(_, i)| Hit::Terminal(i)).chain(found.into_iter().map(|(_, i)| Hit::File(i))).collect()
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        let command = Command::new(&self.state).large().bordered(false).max_h(px(380.));
        let command =
            match self.mode {
                Mode::Commands => command
                    .placeholder("Type a command")
                    .highlight_matches(true)
                    .items(commands(self.rendered).into_iter().map(|c| {
                        CommandItem::new().label(c.label).keywords(c.keywords.iter().copied()).icon(Icon::default().path(c.icon)).action((c.action)())
                    }))
                    // The command's action was sent first, from inside the palette.
                    .on_confirm({
                        let me = me.clone();
                        move |_, _, cx| {
                            let _ = me.update(cx, |_, cx| cx.emit(PaletteEvent::Close));
                        }
                    })
                    .empty(|_, _, _| div().p(px(14.)).text_color(c(theme::MUTED)).child("No command matches.")),
                Mode::Open => command
                    .placeholder("Find a file or a terminal by name")
                    .filterable(false)
                    .items(self.hits.iter().map(|h| self.hit_item(*h)))
                    .on_query({
                        let me = me.clone();
                        move |q, _, cx| {
                            let q = q.to_string();
                            let _ = me.update(cx, |this, cx| this.set_query(&q, cx));
                        }
                    })
                    .on_confirm({
                        let me = me.clone();
                        move |ix, _, cx| {
                            let _ = me.update(cx, |this, cx| this.pick(ix, cx));
                        }
                    })
                    .empty(|_, _, _| div().p(px(14.)).text_color(c(theme::MUTED)).child("No file or terminal matches.")),
            };
        div()
            .id("palette")
            .track_focus(&self.focus)
            // Escape closes at once, even with something typed (the field alone would clear it first).
            .capture_action(cx.listener(|_, _: &Cancel, _, cx| {
                cx.stop_propagation();
                cx.emit(PaletteEvent::Close);
            }))
            .w(px(580.))
            .rounded(px(10.))
            .border_1()
            .border_color(c(theme::LINE_STRONG))
            .bg(c(theme::RAISED))
            .shadow_lg()
            .overflow_hidden()
            .child(command)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use super::{Hit, TerminalEntry, rank, score};

    #[test]
    fn scores_names_before_paths() {
        let s = |q: &str, p: &str| score(q, p);
        assert!(s("work", "src/workspace.rs") > s("work", "docs/network.md"), "a name starting with it beats one containing it");
        assert!(s("space", "src/workspace.rs") > s("space", "space/notes.md"), "the name beats a folder");
        assert!(s("wsp", "src/workspace.rs").is_some(), "letters in order match");
        assert!(s("srcws", "src/workspace.rs").is_some(), "across the path too");
        assert_eq!(s("xyz", "src/workspace.rs"), None);
        assert!(s("main", "src/main.rs") > s("main", "src/deep/folder/main.rs"), "a shorter path wins a tie");
        assert_eq!(s("Work Space", "src/workspace.rs"), s("workspace", "src/workspace.rs"), "spaces and case are ignored");
        assert_eq!(s("", "anything"), Some(0));
    }

    #[test]
    fn lists_terminals_before_files() {
        let terms = vec![
            TerminalEntry { id: "a".into(), name: "server".into(), folder: "~/app".into() },
            TerminalEntry { id: "b".into(), name: "tests".into(), folder: "~/app/tests".into() },
        ];
        let files: Vec<String> = ["README.md", "src/server.rs", "tests/server_test.rs"].map(String::from).to_vec();
        assert_eq!(rank("serv", &terms, &files), vec![Hit::Terminal(0), Hit::File(1), Hit::File(2)]);
        assert_eq!(rank("tests", &terms, &files), vec![Hit::Terminal(1), Hit::File(2)]);
        assert_eq!(rank("app", &terms, &files), vec![Hit::Terminal(0), Hit::Terminal(1)], "terminals are found by their folder too");
        assert_eq!(rank("", &terms, &files).len(), 5, "everything, with nothing typed");
    }
}
