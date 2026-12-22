//! Draws a terminal and handles typing, selection, scrolling and ⌘-click on links and paths.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use futures::StreamExt;
use gpui_kit::component::input::{Copy, Paste, SelectAll};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::complete::{self, Entry, Word};
use super::keys::{self, Mods};
use super::links::{Link, LogicalLine, Question, Span, Target};
use super::mouse::{self, Wheel};
use super::status::Status;
use super::{GridSize, Session};
use crate::bindings::{self, Scope};
use crate::explorer::DraggedPath;
use crate::settings::Settings;
use crate::store::TerminalState;
use crate::theme::{self, c, ca};
use crate::{ClearTerminal, browser, git, paths, ui};

const PAD_X: f32 = 14.;
const PAD_Y: f32 = 10.;
/// Rows the suggestion list shows at once.
const SUGGEST_ROWS: usize = 8;
/// Wide enough for the line under the entries, which says what Enter does and how many more there are.
const SUGGEST_MIN_WIDTH: f32 = 240.;
/// How often a selection dragged past the top or bottom scrolls further.
const AUTOSCROLL_EVERY: Duration = Duration::from_millis(50);
/// How long a ⌘-click waits for the disk: longer than one that was asleep takes to start.
const PATIENCE: Duration = Duration::from_secs(10);

/// Enter pressed: the absolute row it was pressed on, whether a full-screen program had the screen, and the
/// screen's lines then.
struct Asked {
    row: i32,
    alt: bool,
    seen: std::collections::HashSet<String>,
}

impl Asked {
    fn now<T>(term: &alacritty_terminal::Term<T>) -> Self {
        let grid = term.grid();
        let seen = (0..term.screen_lines() as i32)
            .map(|row| (0..term.columns()).map(|c| grid[Line(row)][Column(c)].c).collect::<String>().trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        Asked { row: complete::cursor_mark(term).0, alt: term.mode().contains(TermMode::ALT_SCREEN), seen }
    }
}

pub enum TerminalEvent {
    /// Folder, branch or running program changed.
    Info,
    /// A command finished and the shell is back at its prompt: files and git may have changed.
    CommandDone,
    /// What the program says it is doing changed (`TerminalView::status`): only dots to draw.
    Status,
    Exited,
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    OpenFolder(PathBuf),
    /// Something to tell the user, such as a clicked path that isn't there.
    Notice(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TermInfo {
    pub cwd: PathBuf,
    pub process: Option<String>,
    /// The branch of the terminal's project (`TerminalView::root`), which `cd` does not change.
    pub branch: Option<String>,
}

/// Where the command line being typed starts, and the folder it is typed in.
struct Prompt {
    /// Row (counted from the top of the scrollback) and column, as `complete::typed_line` takes it.
    start: (i32, usize),
    cwd: PathBuf,
    /// The last folder read, kept while this command line is typed.
    folder: Option<(PathBuf, Rc<Vec<Entry>>)>,
}

/// The entries that match the word being typed. There is always at least one.
struct Suggest {
    word: Word,
    items: Vec<Entry>,
    /// The highlighted entry, which Enter types. With none, Enter is the shell's and runs the command.
    selected: Option<usize>,
    /// ↑ or ↓ put the highlight there, so it stays on that entry while the entry still matches.
    picked: bool,
}

#[derive(Clone, Copy)]
struct Layout {
    origin: Point<Pixels>,
    cell_w: Pixels,
    line_h: Pixels,
    hitbox: HitboxId,
}

/// The place under the pointer while ⌘ is held, and the link there.
struct Hover {
    point: GridPoint,
    link: Option<Span>,
    /// The disk's last answer, so that it isn't asked again for each frame drawn.
    answered: Option<(Question, Option<Link>)>,
}

pub struct TerminalView {
    pub state: TerminalState,
    session: Option<Session>,
    pub info: TermInfo,
    /// What the program says it is doing, or how what it did ended.
    pub status: Status,
    /// The project folder (`state.project`, or the folder the shell started in while that is
    /// missing) and its repository's top folder once looked up.
    project_dir: PathBuf,
    project_root: Option<PathBuf>,
    focus: FocusHandle,
    /// Saved folder and the folder used instead, while the saved one is missing.
    missing: Option<(PathBuf, PathBuf)>,
    layout: Rc<Cell<Option<Layout>>>,
    visible: bool,
    command_pending: bool,
    /// When Enter was last sent. A command counts as finished only after output that follows it.
    enter_at: Instant,
    /// Where Enter was last pressed, for reading the last response aloud.
    asked: Option<Asked>,
    /// After a command's check, look once more after the next output, in case that check ran
    /// before the command did (the shell echoing the command also counts as output).
    recheck: bool,
    last_full_check: Instant,
    last_output: Instant,
    checking: bool,
    /// A selection is being dragged (Tern's own, not a program's).
    selecting: bool,
    /// Where the pointer is while a selection is dragged, to keep scrolling while it is past the
    /// top or bottom of the text.
    drag_at: Option<Point<Pixels>>,
    /// The button a program that asked for mouse reports was told was pressed, until it is let go,
    /// and the cell it was last told about (motion within one cell is not reported).
    reported: Option<mouse::Button>,
    report_cell: Option<(usize, usize)>,
    /// Set only while ⌘ is held with the pointer over the terminal.
    hover: Option<Hover>,
    /// The disk is being asked about the link under the pointer.
    looking: bool,
    scroll_px: f32,
    error: Option<String>,
    exited: bool,
    /// The command line being typed at the shell prompt, followed for the suggestion list.
    prompt: Option<Prompt>,
    /// Typing shows the list; Escape and keys that move the cursor or recall history hide it.
    armed: bool,
    suggest: Option<Suggest>,
    _events: Option<Task<()>>,
    _check: Option<Task<()>>,
    _autoscroll: Option<Task<()>>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(mut state: TerminalState, size: (u16, u16), cli_dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let grid = GridSize { cols: size.0.max(2), rows: size.1.max(1), cell_w: 8., cell_h: 17. };
        if state.project.as_os_str().is_empty() {
            state.project = state.cwd.clone();
        }
        let mut view = TerminalView {
            info: TermInfo { cwd: state.cwd.clone(), ..Default::default() },
            status: Status::Idle,
            project_dir: state.project.clone(),
            project_root: None,
            state,
            session: None,
            focus: cx.focus_handle(),
            missing: None,
            layout: Rc::new(Cell::new(None)),
            visible: false,
            command_pending: true,
            enter_at: Instant::now(),
            asked: None,
            recheck: false,
            last_full_check: Instant::now(),
            last_output: Instant::now(),
            checking: false,
            selecting: false,
            drag_at: None,
            reported: None,
            report_cell: None,
            hover: None,
            looking: false,
            scroll_px: 0.,
            error: None,
            exited: false,
            prompt: None,
            armed: false,
            suggest: None,
            _events: None,
            _check: None,
            _autoscroll: None,
        };
        match Session::spawn(&view.state.cwd, grid, cli_dir.as_deref()) {
            Ok(spawned) => {
                if let Some(missing) = spawned.missing {
                    view.missing = Some((missing, spawned.started_in.clone()));
                } else {
                    view.state.cwd = spawned.started_in.clone();
                }
                if !view.project_dir.is_dir() {
                    view.project_dir = spawned.started_in.clone();
                }
                view.info.cwd = spawned.started_in;
                view.session = Some(spawned.session);
                let mut events = spawned.events;
                view._events = Some(cx.spawn(async move |this, cx| {
                    while let Some(first) = events.next().await {
                        let mut batch = vec![first];
                        while let Ok(e) = events.try_recv() {
                            batch.push(e);
                        }
                        if this.update(cx, |this, cx| this.on_events(batch, cx)).is_err() {
                            break;
                        }
                    }
                }));
                view.schedule_check(cx);
                // Show the project name and branch right away, without waiting for the first prompt.
                view.lookup_git(view.info.cwd.clone(), false, cx);
            }
            Err(e) => view.error = Some(format!("Could not start a shell: {e}")),
        }
        view
    }

    /// Type text as if from the keyboard (tests and the control socket).
    pub fn type_text(&mut self, text: &str) {
        self.write(text.replace('\n', "\r").into_bytes());
    }

    /// The visible screen as text, one line per row (for tests).
    pub fn screen_text(&self) -> String {
        let Some(s) = &self.session else { return String::new() };
        let term = s.term.lock();
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        (0..term.screen_lines() as i32)
            .map(|row| {
                let line = &grid[Line(row - offset)];
                let text: String = (0..term.columns()).map(|c| line[Column(c)].c).collect();
                text.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Where the text grid is drawn: left and top of the first cell, cell width and line height, in
    /// window pixels (for tests that click on a character).
    pub fn grid_layout(&self) -> Option<[f32; 4]> {
        self.layout.get().map(|l| [f32::from(l.origin.x), f32::from(l.origin.y), f32::from(l.cell_w), f32::from(l.line_h)])
    }

    /// What came after Enter was last pressed: a command's output, or a program's answer. It is the rows below
    /// the one Enter was pressed on, without the rows that were on screen then, which drops a prompt, an input
    /// box and status lines a program draws again below its answer, and the cursor's row: the next prompt, or
    /// the line being typed. A full-screen program has no rows below: there it is its screen, without what was
    /// on it then. Wrapped rows are joined into their line.
    pub fn last_response(&self) -> Option<String> {
        let asked = self.asked.as_ref()?;
        let s = self.session.as_ref()?;
        let term = s.term.lock();
        let grid = term.grid();
        let history = grid.history_size() as i32;
        let first = if asked.alt { 0 } else { (asked.row + 1 - history).max(-history) };
        let cols = term.columns();
        let cursor = grid.cursor.point.line.0;
        let mut lines: Vec<String> = vec![];
        let mut joined = false;
        for line in first..term.screen_lines() as i32 {
            if line == cursor {
                joined = false;
                continue;
            }
            let row = &grid[Line(line)];
            let text: String = (0..cols).map(|c| row[Column(c)].c).collect();
            let text = text.trim_end().to_string();
            match lines.last_mut() {
                Some(last) if joined => last.push_str(&text),
                _ => lines.push(text),
            }
            joined = row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
        }
        // ponytail: a line the answer shares word for word with the screen at Enter is skipped too; telling
        // them apart needs the program to mark its output (OSC 133), which few CLI models do.
        let text = lines.into_iter().filter(|l| !asked.seen.contains(l.trim())).collect::<Vec<_>>().join("\n");
        let text = text.trim_matches('\n').to_string();
        (!text.trim().is_empty()).then_some(text)
    }

    /// The selected text, if any (for tests).
    pub fn selection_text(&self) -> Option<String> {
        self.session.as_ref().and_then(|s| s.term.lock().selection_to_string())
    }

    /// Whether the disk is still being asked about the link under the pointer (for tests).
    pub fn is_looking(&self) -> bool {
        self.looking
    }

    /// The text of the link underlined under the pointer (for tests).
    pub fn link_text(&self) -> Option<String> {
        let span = self.hover.as_ref()?.link.as_ref()?;
        let term = self.session.as_ref()?.term.lock();
        let (grid, lines) = (term.grid(), term.topmost_line()..=term.bottommost_line());
        let rows = span.rows().filter(|(line, cols)| lines.contains(&Line(*line)) && cols.end <= term.columns());
        let cells = rows.flat_map(|(line, cols)| cols.map(move |col| &grid[Line(line)][Column(col)]));
        Some(cells.filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER)).map(|c| c.c).collect())
    }

    /// Folder to save. While still in the fallback folder, the original (missing) folder is kept
    /// so a drive that is not connected right now does not lose the path.
    pub fn saved_cwd(&mut self) -> PathBuf {
        if let Some((saved, fallback)) = &self.missing {
            if self.info.cwd == *fallback {
                return saved.clone();
            }
            self.missing = None;
        }
        self.info.cwd.clone()
    }

    /// The project folder the file browser and Git panel show: the repository the terminal was
    /// opened in, or that folder outside one. It stays put when the shell changes folder.
    pub fn root(&self) -> PathBuf {
        self.project_root.clone().unwrap_or_else(|| self.project_dir.clone())
    }

    /// The repository the terminal was opened in. None outside one, before it has been looked up, and
    /// while the folder it was opened in is missing and its shell started in another.
    pub fn repository(&self) -> Option<PathBuf> {
        self.project_root.clone().filter(|_| self.project_dir == self.state.project)
    }

    pub fn display_name(&self) -> String {
        self.state.title.clone().unwrap_or_else(|| paths::file_name(&self.root()))
    }

    /// The name on its tab: the tabs of one project share its folder, so a tab is named after the
    /// folder it is in rather than the project.
    pub fn tab_name(&self) -> String {
        self.state.title.clone().unwrap_or_else(|| paths::file_name(&self.info.cwd))
    }

    pub fn grid_size(&self) -> Option<(u16, u16)> {
        self.session.as_ref().map(|s| (s.size.cols, s.size.rows))
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            self.hover = None;
            if visible {
                self.set_status(self.status, cx);
                cx.notify();
            }
        }
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        // That something finished or failed is news only until its terminal is looked at.
        let status = if self.visible && status.is_over() { Status::Idle } else { status };
        if status != self.status {
            self.status = status;
            cx.emit(TerminalEvent::Status);
        }
    }

    /// A program that has ended no longer works or waits, though it may not have said so (it was
    /// killed). That it finished or failed stays for the user to find, as the protocol asks.
    fn program_ended(&mut self, cx: &mut Context<Self>) {
        if !self.status.is_over() {
            self.set_status(Status::Idle, cx);
        }
    }

    /// The suggestion list's entries and the highlighted one (for tests).
    pub fn suggestions(&self) -> (Vec<String>, Option<usize>) {
        match &self.suggest {
            Some(s) => (s.items.iter().map(|e| e.name.clone()).collect(), s.selected),
            None => (vec![], None),
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.forget_prompt(cx);
        if let Some(s) = &self.session {
            // Ctrl+L redraws the prompt at the top; the scrollback is cleared too.
            s.term.lock().grid_mut().clear_history();
            s.write(&b"\x0c"[..]);
        }
        cx.notify();
    }

    fn write(&mut self, bytes: Vec<u8>) {
        if let Some(s) = &self.session {
            if bytes.contains(&b'\r') || bytes.contains(&b'\n') {
                self.command_pending = true;
                self.enter_at = Instant::now();
                self.asked = Some(Asked::now(&s.term.lock()));
            }
            s.write(bytes);
        }
    }

    // ---------- engine events ----------

    fn on_events(&mut self, batch: Vec<TermEvent>, cx: &mut Context<Self>) {
        let mut woke = false;
        for event in batch {
            match event {
                TermEvent::Wakeup => woke = true,
                TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
                TermEvent::ChildExit(_) | TermEvent::Exit => {
                    if !self.exited {
                        self.exited = true;
                        cx.emit(TerminalEvent::Exited);
                    }
                }
                TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                TermEvent::ClipboardLoad(_, format) => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.write(format(&text).into_bytes());
                    }
                }
                TermEvent::ColorRequest(index, format) => {
                    let rgb = self.session.as_ref().map(|s| index_rgb(index, s.term.lock().colors())).unwrap_or_default();
                    self.write(format(rgb).into_bytes());
                }
                TermEvent::TextAreaSizeRequest(format) => {
                    if let Some(s) = &self.session {
                        let size = s.size.window_size();
                        self.write(format(size).into_bytes());
                    }
                }
                _ => {}
            }
        }
        if woke {
            self.last_output = Instant::now();
            if let Some(status) = self.session.as_ref().and_then(|s| s.news.take()) {
                self.set_status(status, cx);
            }
            if self.armed {
                self.refresh_suggestions(cx);
            }
            if self.visible {
                cx.notify();
            }
            self.schedule_check(cx);
        }
    }

    /// After output, watch for the program in the foreground to change, and once a command has
    /// finished (Enter was pressed, output paused, shell back at its prompt) re-read the folder
    /// and git branch. Programs printing output never trigger the git lookup.
    fn schedule_check(&mut self, cx: &mut Context<Self>) {
        if self._check.is_some() {
            return;
        }
        self._check = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                match this.update(cx, |this, cx| this.check(cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
            let _ = this.update(cx, |this, _| this._check = None);
        }));
    }

    /// Returns true to keep watching.
    fn check(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = &self.session else { return false };
        let quiet = self.last_output.elapsed() >= Duration::from_millis(300);
        let process = session.foreground();
        if process != self.info.process && (process.is_some() || quiet) {
            if self.info.process.is_some() {
                self.program_ended(cx);
            }
            self.info.process = process.clone();
            cx.emit(TerminalEvent::Info);
        }
        if !quiet {
            return true;
        }
        if process.is_some() {
            return false; // a program is running: the shell's folder cannot change meanwhile
        }
        // The shell is at its prompt and output has paused. Reading its folder is a system call,
        // so do it every time; git is asked only when the folder changed or a command finished.
        let cwd = self.session.as_ref().and_then(Session::cwd).unwrap_or_else(|| self.info.cwd.clone());
        // Also one too short-lived to be seen above, such as `cat` of a recorded report.
        self.program_ended(cx);
        let moved = cwd != self.info.cwd;
        let after_command = self.command_pending && self.last_output > self.enter_at;
        let confirm = self.recheck && self.last_output > self.last_full_check;
        if moved || after_command || confirm {
            if self.checking {
                return true; // the previous lookup is still running; look again shortly
            }
            self.recheck = after_command;
            self.command_pending = false;
            self.last_full_check = Instant::now();
            self.lookup_git(cwd, true, cx);
        }
        false
    }

    /// Reads the project's repository and branch in the background, and updates the terminal's
    /// info with them and `cwd`. A command may have switched the branch or made the repository.
    fn lookup_git(&mut self, cwd: PathBuf, command_done: bool, cx: &mut Context<Self>) {
        self.checking = true;
        let lookup = cx.background_spawn({
            let project = self.project_dir.clone();
            async move { git::head(&project) }
        });
        cx.spawn(async move |this, cx| {
            let (root, branch) = lookup.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                let info = TermInfo { cwd, process: this.info.process.clone(), branch };
                if info != this.info || root != this.project_root {
                    this.info = info;
                    this.project_root = root;
                    cx.emit(TerminalEvent::Info);
                }
                if command_done {
                    cx.emit(TerminalEvent::CommandDone);
                }
            });
        })
        .detach();
    }

    /// Reads the branch again, after Tern switched it.
    pub fn refresh_branch(&mut self, cx: &mut Context<Self>) {
        if !self.checking {
            self.lookup_git(self.info.cwd.clone(), false, cx);
        }
    }

    // ---------- input ----------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        // GPUI leaves Caps Lock out of the character a key types (only Shift and Option count), so
        // the terminal applies it; the editor gets its text from macOS, which does.
        let m = Mods { ctrl: k.modifiers.control, alt: k.modifiers.alt, shift: k.modifiers.shift, cmd: k.modifiers.platform, caps_lock: window.capslock().on };
        if self.suggest.is_some() && self.suggestion_key(&k.key, m, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(session) = &self.session else { return };
        let app_cursor = session.term.lock().mode().contains(TermMode::APP_CURSOR);
        let Some(bytes) = keys::to_bytes(&k.key, k.key_char.as_deref(), m, app_cursor) else { return };
        {
            let mut term = session.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        self.follow_typing(&k.key, k.key_char.as_deref(), m, cx);
        self.write(bytes);
        cx.stop_propagation();
    }

    // ---------- suggestions ----------

    /// Follows the command line typed at the prompt, so the suggestion list can show what matches
    /// the word being typed. Keys that move the cursor or recall history hide the list; Enter,
    /// Ctrl+C and the like start a new command line.
    fn follow_typing(&mut self, key: &str, text: Option<&str>, m: Mods, cx: &mut Context<Self>) {
        let ends_line = key == "enter" || (m.ctrl && !m.cmd && matches!(key, "c" | "d" | "g" | "j" | "l" | "m" | "o"));
        if ends_line {
            self.forget_prompt(cx);
            return;
        }
        let printable = text.is_some_and(|t| !t.is_empty() && !t.chars().any(char::is_control));
        let editing = !m.cmd && if m.ctrl { matches!(key, "h" | "u" | "w") } else { printable || key == "backspace" };
        if !editing {
            self.armed = false;
            self.hide_suggestions(cx);
            return;
        }
        if self.prompt.is_none() {
            self.prompt = self.prompt_at_cursor();
        }
        self.armed = self.prompt.is_some();
    }

    /// A command line starting at the cursor, when the shell is waiting at its prompt (no program
    /// in the foreground, not a full-screen program).
    fn prompt_at_cursor(&self) -> Option<Prompt> {
        let s = self.session.as_ref()?;
        let start = {
            let term = s.term.lock();
            if term.mode().contains(TermMode::ALT_SCREEN) {
                return None;
            }
            complete::cursor_mark(&term)
        };
        if s.foreground().is_some() {
            return None;
        }
        let cwd = s.cwd().unwrap_or_else(|| self.info.cwd.clone());
        Some(Prompt { start, cwd, folder: None })
    }

    fn forget_prompt(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        self.armed = false;
        self.hide_suggestions(cx);
    }

    fn hide_suggestions(&mut self, cx: &mut Context<Self>) {
        if self.suggest.take().is_some() {
            cx.notify();
        }
    }

    /// Reads the command line from the screen and lists the entries that match the word being typed.
    fn refresh_suggestions(&mut self, cx: &mut Context<Self>) {
        let (Some(s), Some(prompt)) = (&self.session, self.prompt.as_mut()) else { return };
        let Some(line) = complete::typed_line(&s.term.lock(), prompt.start) else {
            // The command line is no longer where it started (the screen was cleared, or output
            // came first): start again from the next key typed.
            self.forget_prompt(cx);
            return;
        };
        let found = complete::parse(&line).and_then(|word| {
            let dir = if word.dir.is_empty() { prompt.cwd.clone() } else { paths::resolve(&prompt.cwd, &word.dir, &paths::home()) };
            let entries = match &prompt.folder {
                Some((d, entries)) if *d == dir => entries.clone(),
                _ => {
                    let entries = Rc::new(complete::read_folder(&dir)?);
                    prompt.folder = Some((dir, entries.clone()));
                    entries
                }
            };
            let items = complete::matching(&entries, &word);
            (!items.is_empty()).then_some((word, items))
        });
        // An entry the user picked stays highlighted while it still matches. Otherwise the highlight
        // is worked out again, as what was typed may by now be a folder's whole name.
        let picked = self.suggest.take().filter(|s| s.picked).and_then(|s| Some(s.items.get(s.selected?)?.name.clone()));
        self.suggest = found.map(|(word, items)| {
            let kept = picked.and_then(|p| items.iter().position(|e| e.name == p));
            let selected = kept.or_else(|| word.first_choice(&items));
            Suggest { word, items, selected, picked: kept.is_some() }
        });
    }

    /// Enter, Tab, ↑, ↓ and Escape work the suggestion list while it is shown. True when the key
    /// was used.
    fn suggestion_key(&mut self, key: &str, m: Mods, cx: &mut Context<Self>) -> bool {
        if m.cmd || m.ctrl || m.alt || m.shift || self.scrolled_back() {
            return false;
        }
        let selected = self.suggest.as_ref().and_then(|s| s.selected);
        match key {
            // Enter types only an entry that is highlighted: with none, it runs the command.
            "enter" => match selected {
                Some(ix) => self.accept_suggestion(ix, cx),
                None => return false,
            },
            "tab" => self.accept_suggestion(selected.unwrap_or(0), cx),
            "down" => self.move_suggestion(1, cx),
            "up" => self.move_suggestion(-1, cx),
            "escape" => {
                self.armed = false;
                self.hide_suggestions(cx);
            }
            _ => return false,
        }
        true
    }

    /// The scrollback is shown, so the list is not drawn and its keys are the shell's.
    fn scrolled_back(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.term.lock().grid().display_offset() != 0)
    }

    fn move_suggestion(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(s) = self.suggest.as_mut() {
            // With nothing highlighted, ↓ starts at the first entry and ↑ at the last.
            let from = s.selected.map_or(if by > 0 { -1 } else { 0 }, |i| i as isize);
            s.selected = Some((from + by).rem_euclid(s.items.len() as isize) as usize);
            s.picked = true;
            cx.notify();
        }
    }

    /// Types the rest of an entry's name. A folder ends in a slash, so its own entries are suggested
    /// next, with none highlighted: Enter then runs the command.
    fn accept_suggestion(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(s) = self.suggest.take() else { return };
        let Some(entry) = s.items.get(ix) else { return };
        if let Some(session) = &self.session {
            session.term.lock().scroll_display(Scroll::Bottom);
        }
        self.armed = true;
        self.write(complete::completion(&s.word, entry));
        cx.notify();
    }

    /// The list under the word being typed (above it near the bottom of the terminal).
    fn render_suggestions(&self, family: SharedString, font_size: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sug = self.suggest.as_ref()?;
        let l = self.layout.get()?;
        let session = self.session.as_ref()?;
        let (row, col, rows, cols) = {
            let term = session.term.lock();
            if term.grid().display_offset() != 0 {
                return None;
            }
            let p = term.grid().cursor.point;
            (p.line.0, p.column.0, term.screen_lines() as i32, term.columns())
        };
        let (cell_w, line_h) = (f32::from(l.cell_w), f32::from(l.line_h));
        let shown = sug.items.len().min(SUGGEST_ROWS);
        let first = sug.selected.unwrap_or(0).saturating_sub(SUGGEST_ROWS - 1);
        let more = sug.items.len() - shown;
        let item_h = line_h + 4.;
        // The entries, and a last line that says what Enter does now.
        let height = (shown + 1) as f32 * item_h + 10.;
        let longest = sug.items[first..first + shown].iter().map(|e| e.name.chars().count() + e.dir as usize).max().unwrap_or(0);
        let area_w = cols as f32 * cell_w;
        let width = ((longest + 2) as f32 * cell_w + 44.).clamp(area_w.min(SUGGEST_MIN_WIDTH), area_w.min(520.));
        let word_col = col.saturating_sub(sug.word.typed.chars().count());
        let left = PAD_X + (word_col as f32 * cell_w).min(area_w - width).max(0.);
        let below = PAD_Y + (row + 1) as f32 * line_h + 2.;
        let above = PAD_Y + row as f32 * line_h - height - 2.;
        let top = if below + height <= PAD_Y + rows as f32 * line_h || above < 0. { below } else { above };

        let items = sug.items[first..first + shown].iter().enumerate().map(|(i, e)| {
            let ix = first + i;
            let selected = sug.selected == Some(ix);
            let label = if e.dir { format!("{}/", e.name) } else { e.name.clone() };
            let color = if selected { theme::TEXT_STRONG } else { theme::TEXT_SOFT };
            div()
                .id(("suggestion", ix))
                .h(px(item_h))
                .mx(px(4.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(4.))
                .when(selected, |d| d.bg(c(theme::RAISED)))
                .when(!selected, |d| d.hover(|s| s.bg(c(theme::HOVER))))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.accept_suggestion(ix, cx);
                    }),
                )
                .child(ui::icon(if e.dir { "icons/folder.svg" } else { "icons/file.svg" }, 13.))
                .child(div().flex_1().min_w_0().truncate().text_color(c(color)).child(label))
        });
        let list = div()
            .id("suggestions")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .py(px(4.))
            .bg(c(theme::SURFACE))
            .border_1()
            .border_color(c(theme::LINE_STRONG))
            .rounded(px(6.))
            .shadow_md()
            .occlude()
            .font_family(family)
            .text_size(px(font_size))
            .children(items)
            .child(
                div()
                    .h(px(item_h))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(11.5))
                    .text_color(c(theme::FAINT))
                    .child(div().flex_none().child(if sug.selected.is_some() { "Enter or Tab to pick" } else { "↓ or Tab to pick" }))
                    .when(more > 0, |d| d.child(div().flex_1().min_w_0().truncate().text_right().child(format!("{more} more")))),
            );
        Some(list.into_any_element())
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.session.as_ref().and_then(|s| s.term.lock().selection_to_string()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        // Files copied in Finder come with their names as text, which lead nowhere: their paths are typed, as
        // when they are dropped.
        let files = item.entries().iter().find_map(|e| if let ClipboardEntry::ExternalPaths(files) = e { Some(files.paths()) } else { None });
        if let Some(files) = files {
            return self.drop_paths(files, window, cx);
        }
        let Some(session) = &self.session else { return };
        let bytes = match item.text() {
            Some(text) => keys::paste_bytes(&text, session.term.lock().mode().contains(TermMode::BRACKETED_PASTE)),
            // An image (a screenshot) has no text to type. Claude Code, Codex and other agents take an
            // image from the clipboard on Ctrl+V, so ⌘V sends that to a program; at the shell's prompt
            // Ctrl+V would only wait for a key to insert literally, so it sends nothing there.
            None if item.entries().iter().any(|e| matches!(e, ClipboardEntry::Image(_))) && session.runs_program() => keys::IMAGE_PASTE.to_vec(),
            None => return,
        };
        session.term.lock().scroll_display(Scroll::Bottom);
        self.write(bytes);
    }

    /// Files dropped from the file browser or Finder: their paths are typed at the prompt (as a paste, so
    /// Claude Code attaches dropped images), and the terminal takes focus.
    fn drop_paths(&mut self, dropped: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let bracketed = session.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        session.term.lock().scroll_display(Scroll::Bottom);
        self.write(keys::paste_bytes(&paths::drop_text(dropped), bracketed));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &self.session {
            let mut term = s.term.lock();
            let top = GridPoint::new(Line(-(term.history_size() as i32)), Column(0));
            let bottom = GridPoint::new(Line(term.screen_lines() as i32 - 1), Column(term.columns() - 1));
            let mut sel = Selection::new(SelectionType::Simple, top, Side::Left);
            sel.update(bottom, Side::Right);
            term.selection = Some(sel);
        }
        cx.notify();
    }

    fn clear_action(&mut self, _: &ClearTerminal, _: &mut Window, cx: &mut Context<Self>) {
        self.clear(cx);
    }

    /// The 0-based screen cell under `pos`, held to the grid when the pointer is outside it.
    fn screen_cell(&self, pos: Point<Pixels>) -> Option<(usize, usize)> {
        let l = self.layout.get()?;
        let s = self.session.as_ref()?;
        let term = s.term.lock();
        let x = f32::from(pos.x - l.origin.x).max(0.);
        let y = f32::from(pos.y - l.origin.y).max(0.);
        let col = ((x / f32::from(l.cell_w)) as usize).min(term.columns().saturating_sub(1));
        let row = ((y / f32::from(l.line_h)) as usize).min(term.screen_lines().saturating_sub(1));
        Some((col, row))
    }

    /// The grid point under `pos`, for selecting. Above the text it is the start of the top row and
    /// below it the end of the bottom row, so a selection dragged past an edge takes whole rows.
    fn grid_point(&self, pos: Point<Pixels>) -> Option<(GridPoint, Side)> {
        let l = self.layout.get()?;
        let s = self.session.as_ref()?;
        let term = s.term.lock();
        let (cols, rows) = (term.columns(), term.screen_lines());
        let offset = term.grid().display_offset() as i32;
        let x = f32::from(pos.x - l.origin.x).max(0.);
        let y = f32::from(pos.y - l.origin.y);
        let cw = f32::from(l.cell_w);
        let (row, col, side) = if y < 0. {
            (0, 0, Side::Left)
        } else if y >= rows as f32 * f32::from(l.line_h) {
            (rows as i32 - 1, cols.saturating_sub(1), Side::Right)
        } else {
            let col = ((x / cw) as usize).min(cols.saturating_sub(1));
            let side = if x % cw > cw / 2. { Side::Right } else { Side::Left };
            ((y / f32::from(l.line_h)) as i32, col, side)
        };
        Some((GridPoint::new(Line(row - offset), Column(col)), side))
    }

    /// True when the running program asked for mouse reports and `mods` does not ask for Tern's own
    /// selection instead (Shift, as in other terminals).
    fn reports_mouse(&self, mods: &Modifiers) -> bool {
        !mods.shift && self.session.as_ref().is_some_and(|s| mouse::reporting(*s.term.lock().mode()))
    }

    /// Sends a mouse report for the cell under `pos`, made by `make` from the program's modes.
    fn send_report(&mut self, pos: Point<Pixels>, mods: &Modifiers, make: impl FnOnce(TermMode, usize, usize, Mods) -> Option<Vec<u8>>) {
        let Some((col, row)) = self.screen_cell(pos) else { return };
        let Some(mode) = self.session.as_ref().map(|s| *s.term.lock().mode()) else { return };
        let m = Mods { ctrl: mods.control, alt: mods.alt, shift: mods.shift, cmd: mods.platform, ..Mods::default() };
        self.report_cell = Some((col, row));
        if let Some(bytes) = make(mode, col, row, m).filter(|b| !b.is_empty()) {
            self.write(bytes);
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let button = match e.button {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            _ => return,
        };
        if e.modifiers.platform && button == mouse::Button::Left {
            if let Some((point, _)) = self.grid_point(e.position) {
                self.open_at(point, cx);
            }
            return;
        }
        // A program that asked for mouse reports (Claude Code, Codex) places its cursor, selects
        // and scrolls its own view from them.
        if self.reports_mouse(&e.modifiers) {
            if let Some(s) = &self.session {
                s.term.lock().selection = None;
            }
            self.send_report(e.position, &e.modifiers, |mode, col, row, m| Some(mouse::press(mode, button, col, row, m)));
            self.reported = Some(button);
            cx.notify();
            return;
        }
        if button != mouse::Button::Left {
            return;
        }
        let Some((point, side)) = self.grid_point(e.position) else { return };
        let ty = match e.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        if let Some(s) = &self.session {
            let mut term = s.term.lock();
            match term.selection.as_mut() {
                Some(sel) if e.modifiers.shift => sel.update(point, side),
                // A plain click starts an empty selection; it is dropped on release if nothing was dragged.
                _ => term.selection = Some(Selection::new(ty, point, side)),
            }
        }
        self.selecting = true;
        self.drag_at = Some(e.position);
        cx.notify();
    }

    /// The pointer moved over the terminal with no drag going on: programs that asked for all
    /// motion (Claude Code highlights what is under the pointer) are told about it. With ⌘ held the
    /// pointer is Tern's, for links, as the click is.
    fn hover_move(&mut self, e: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        if self.selecting || self.reported.is_some() || e.pressed_button.is_some() || e.modifiers.platform || !self.reports_mouse(&e.modifiers) {
            return;
        }
        if self.screen_cell(e.position) != self.report_cell {
            self.send_report(e.position, &e.modifiers, |mode, col, row, m| mouse::motion(mode, None, col, row, m));
        }
    }

    /// The pointer moved anywhere, in the window or outside it, during a drag that started in this
    /// terminal: a selection follows it (and scrolls while it is past the top or bottom), and a
    /// program that was sent a press is sent the drag.
    fn drag_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            if e.pressed_button != Some(MouseButton::Left) {
                // The button was let go where no release reached us.
                return self.end_selection(cx);
            }
            self.drag_at = Some(e.position);
            self.extend_selection(e.position);
            if self.edge_lines(e.position) != 0 {
                self.autoscroll(cx);
            }
            cx.notify();
        } else if let Some(button) = self.reported {
            if e.pressed_button.is_none() {
                let up = MouseUpEvent { button: MouseButton::Left, position: e.position, modifiers: e.modifiers, click_count: 1 };
                return self.mouse_up(&up, window, cx);
            }
            if self.screen_cell(e.position) != self.report_cell {
                self.send_report(e.position, &e.modifiers, |mode, col, row, m| mouse::motion(mode, Some(button), col, row, m));
            }
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(button) = self.reported.take() {
            self.send_report(e.position, &e.modifiers, |mode, col, row, m| Some(mouse::release(mode, button, col, row, m)));
        }
        if self.selecting && e.button == MouseButton::Left {
            self.end_selection(cx);
        }
    }

    fn end_selection(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        self.drag_at = None;
        self._autoscroll = None;
        if let Some(s) = &self.session {
            let mut term = s.term.lock();
            if term.selection.as_ref().is_some_and(|sel| sel.is_empty()) {
                term.selection = None;
            }
        }
        cx.notify();
    }

    fn extend_selection(&mut self, pos: Point<Pixels>) {
        let Some((point, side)) = self.grid_point(pos) else { return };
        if let Some(s) = &self.session
            && let Some(sel) = s.term.lock().selection.as_mut()
        {
            sel.update(point, side);
        }
    }

    /// Lines to scroll each step for a selection dragged to `pos`: positive above the text (towards
    /// older output), negative below it, faster the further past the edge; 0 inside.
    fn edge_lines(&self, pos: Point<Pixels>) -> i32 {
        let (Some(l), Some(s)) = (self.layout.get(), &self.session) else { return 0 };
        let line_h = f32::from(l.line_h);
        let top = f32::from(l.origin.y);
        let bottom = top + s.term.lock().screen_lines() as f32 * line_h;
        let y = f32::from(pos.y);
        let lines = |past: f32| 1 + ((past / (line_h * 2.)) as i32).min(15);
        if y < top {
            lines(top - y)
        } else if y >= bottom {
            -lines(y - bottom)
        } else {
            0
        }
    }

    /// Keeps scrolling a selection dragged past the top or bottom of the text, while the pointer
    /// stays there, even if it does not move.
    fn autoscroll(&mut self, cx: &mut Context<Self>) {
        if self._autoscroll.is_some() {
            return;
        }
        self._autoscroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL_EVERY).await;
                match this.update(cx, |this, cx| this.autoscroll_step(cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
            let _ = this.update(cx, |this, _| this._autoscroll = None);
        }));
    }

    /// Returns true to keep scrolling.
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.drag_at.filter(|_| self.selecting) else { return false };
        let lines = self.edge_lines(pos);
        let Some(s) = self.session.as_ref().filter(|_| lines != 0) else { return false };
        s.term.lock().scroll_display(Scroll::Delta(lines));
        self.extend_selection(pos);
        cx.notify();
        true
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.layout.get() else { return };
        let Some(s) = &self.session else { return };
        let dy = f32::from(e.delta.pixel_delta(l.line_h).y);
        self.scroll_px += dy;
        let lines = (self.scroll_px / f32::from(l.line_h)) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_px -= lines as f32 * f32::from(l.line_h);
        let Some((col, row)) = self.screen_cell(e.position) else { return };
        let m = &e.modifiers;
        let mods = Mods { ctrl: m.control, alt: m.alt, shift: m.shift, cmd: m.platform, ..Mods::default() };
        let action = mouse::wheel(*s.term.lock().mode(), lines, col, row, mods);
        match action {
            Wheel::Send(bytes) => {
                if !bytes.is_empty() {
                    self.write(bytes);
                }
            }
            Wheel::Scrollback(n) => {
                s.term.lock().scroll_display(Scroll::Delta(n));
                // A selection being dragged grows to wherever the pointer now is in the text.
                if self.selecting {
                    self.extend_selection(e.position);
                }
                cx.notify();
            }
        }
    }

    // ---------- links ----------

    /// What decides which link is at `point`.
    fn question(&self, point: GridPoint) -> Option<Question> {
        let s = self.session.as_ref()?;
        let line = LogicalLine::read(&s.term.lock(), point);
        // Agents often print paths from the repository's top folder, whatever folder the shell is in.
        let mut from = if self.is_remote() { vec![] } else { vec![self.info.cwd.clone(), self.root()] };
        from.dedup();
        Some(Question::new(line, from))
    }

    /// A program that shows another computer's terminal is running, so the paths on screen are that computer's.
    fn is_remote(&self) -> bool {
        matches!(self.info.process.as_deref(), Some("ssh" | "autossh" | "mosh" | "mosh-client" | "et"))
    }

    /// ⌘-click: open the file (at its line), folder or address under the pointer.
    fn open_at(&mut self, point: GridPoint, cx: &mut Context<Self>) {
        let Some(question) = self.question(point) else { return };
        if let Some(link) = question.answer_at_once() {
            return self.follow(link.map(|l| l.target), false, cx);
        }
        let answer = cx.background_spawn(async move {
            let target = question.ask_disk().map(|l| l.target);
            let folder = matches!(&target, Some(Target::Path { path, .. }) if path.is_dir());
            (target, folder)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.with_timeout(PATIENCE, cx.background_executor()).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok((target, folder)) => this.follow(target, folder, cx),
                Err(_) => cx.emit(TerminalEvent::Notice("The disk isn't answering, so Tern can't open this.".into())),
            });
        })
        .detach();
    }

    fn follow(&mut self, target: Option<Target>, folder: bool, cx: &mut Context<Self>) {
        match target {
            Some(Target::Url(url)) => browser::open(url, cx),
            Some(Target::Path { path, .. }) if folder => cx.emit(TerminalEvent::OpenFolder(path)),
            Some(Target::Path { path, line, column }) => cx.emit(TerminalEvent::OpenFile { path, line, column }),
            Some(Target::Missing(path)) if self.is_remote() => cx.emit(TerminalEvent::Notice(format!("{path} is on another computer, so Tern can't open it."))),
            Some(Target::Missing(path)) => cx.emit(TerminalEvent::Notice(format!("Can't find {path}."))),
            None => {}
        }
    }

    /// Follows the pointer while ⌘ is held, to underline the link it is on. Called for every move in the
    /// window and for ⌘ itself, so it does nothing without ⌘ and looks again only on another cell.
    pub fn hover_links(&mut self, command: bool, window: &Window, cx: &mut Context<Self>) {
        // Not `is_hovered`, which is false after typing until the pointer moves.
        let over = command && self.layout.get().is_some_and(|l| l.hitbox.should_handle_scroll(window));
        let point = if over { self.grid_point(window.mouse_position()).map(|(point, _)| point) } else { None };
        if point == self.hover.as_ref().map(|h| h.point) {
            return;
        }
        let before = self.hover.as_ref().and_then(|h| h.link.clone());
        self.look(point, cx);
        if before.as_ref() != self.hover.as_ref().and_then(|h| h.link.as_ref()) {
            cx.notify();
        }
    }

    /// Looks for the link to underline at `point`. A path is looked for in the background, since the disk may
    /// take long to answer, and one at a time, or a pointer moved along a path on a drive that stopped
    /// answering would leave a thread waiting for each cell.
    fn look(&mut self, point: Option<GridPoint>, cx: &mut Context<Self>) {
        let answered = self.hover.take().and_then(|h| h.answered);
        let Some((point, question)) = point.and_then(|point| Some((point, self.question(point)?))) else { return };
        let known = match &answered {
            Some((asked, link)) if question.is(asked) => Some(link.clone()),
            _ => question.answer_at_once(),
        };
        let link = match (&known, &answered) {
            (Some(link), _) => link.as_ref(),
            // Along the same link, its underline stays meanwhile.
            (None, Some((asked, Some(link)))) if question.still_on(link, asked) => Some(link),
            _ => None,
        };
        let link = link.filter(|link| !matches!(link.target, Target::Missing(_))).and_then(|link| question.span(link));
        self.hover = Some(Hover { point, link, answered });
        if known.is_some() || self.looking {
            return;
        }
        self.looking = true;
        let answer = cx.background_spawn(async move {
            let link = question.ask_disk();
            (question, link)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.looking = false;
                if let Some(hover) = &mut this.hover {
                    hover.answered = Some(answer);
                    // The frame underlines it, or asks again if the pointer or the text has moved on.
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Lines to draw under the link the pointer is on. A frame drawn while ⌘ is held may be there for new
    /// output, a scroll or another size, so the link is looked up again rather than drawn where it was.
    fn link_underline(&mut self, bounds: &Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) -> Vec<Bounds<Pixels>> {
        // Not over the terminal any more when a file opened beside it and took the place under the pointer.
        let over = self.hover.is_some() && bounds.contains(&window.mouse_position());
        let here = if over { self.grid_point(window.mouse_position()).map(|(here, _)| here) } else { None };
        self.look(here, cx);
        let (Some(span), Some(l), Some(s)) = (self.hover.as_ref().and_then(|h| h.link.as_ref()), self.layout.get(), &self.session) else { return vec![] };
        let (offset, rows) = {
            let term = s.term.lock();
            (term.grid().display_offset() as i32, term.screen_lines() as i32)
        };
        let shown = span.rows().map(|(line, cols)| (line + offset, cols)).filter(|(row, _)| (0..rows).contains(row));
        shown
            .map(|(row, cols)| {
                let at = point(l.origin.x + l.cell_w * cols.start as f32, l.origin.y + l.line_h * (row + 1) as f32 - px(2.));
                Bounds::new(at, size(l.cell_w * cols.len() as f32, px(1.)))
            })
            .collect()
    }
}

// ---------- colours ----------

fn index_rgb(index: usize, colors: &Colors) -> Rgb {
    if let Some(rgb) = colors[index] {
        return rgb;
    }
    let hex = match index {
        0..=15 => theme::ansi(index),
        16..=231 => {
            let i = index - 16;
            let level = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u32 };
            (level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6)
        }
        232..=255 => {
            let g = (8 + (index - 232) * 10) as u32;
            (g << 16) | (g << 8) | g
        }
        256 => theme::hex(theme::TEXT),  // foreground
        257 => theme::hex(theme::BG),    // background
        258 => theme::hex(theme::AMBER), // cursor
        259..=266 => dim(theme::ansi(index - 259)),
        267 => theme::hex(theme::TEXT_STRONG), // bright foreground
        _ => theme::hex(theme::MUTED),         // dim foreground
    };
    Rgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
}

/// A third of the way towards the background: darker in the dark theme, lighter in the light one.
fn dim(hex: u32) -> u32 {
    theme::mix(hex, theme::hex(theme::BG), 0.34)
}

fn resolve(color: Color, colors: &Colors) -> Hsla {
    let rgb = match color {
        Color::Spec(rgb) => rgb,
        Color::Named(n) => index_rgb(n as usize, colors),
        Color::Indexed(i) => index_rgb(i as usize, colors),
    };
    theme::rgba(rgb.r, rgb.g, rgb.b)
}

// ---------- drawing ----------

struct TextPiece {
    origin: Point<Pixels>,
    line: ShapedLine,
}

struct Frame {
    backgrounds: Vec<(Bounds<Pixels>, Hsla)>,
    text: Vec<TextPiece>,
    cursor: Vec<(Bounds<Pixels>, Hsla)>,
    link: Vec<Bounds<Pixels>>,
    line_h: Pixels,
    hitbox: Hitbox,
}

#[derive(Clone, PartialEq)]
struct Style {
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

// Everything a frame is drawn from, passed by the one place that draws: a struct for it would
// only be built to be taken apart again, on every frame.
#[allow(clippy::too_many_arguments)]
fn build_frame(
    session_term: &std::sync::Arc<alacritty_terminal::sync::FairMutex<alacritty_terminal::Term<super::Listener>>>,
    bounds: Bounds<Pixels>,
    family: SharedString,
    font_size: Pixels,
    focused: bool,
    layout_out: &Rc<Cell<Option<Layout>>>,
    resize: &mut dyn FnMut(GridSize),
    window: &mut Window,
) -> Frame {
    let base = font(family);
    let ts = window.text_system();
    let font_id = ts.resolve_font(&base);
    let cell_w = ts.advance(font_id, font_size, 'm').map(|s| s.width).unwrap_or(px(8.));
    let line_h = (font_size * 1.3).round();
    let origin = point(bounds.origin.x + px(PAD_X), bounds.origin.y + px(PAD_Y));
    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
    layout_out.set(Some(Layout { origin, cell_w, line_h, hitbox: hitbox.id }));

    let cols = (f32::from(bounds.size.width - px(PAD_X * 2.)) / f32::from(cell_w)).floor().max(2.) as u16;
    let rows = (f32::from(bounds.size.height - px(PAD_Y * 2.)) / f32::from(line_h)).floor().max(1.) as u16;
    resize(GridSize { cols, rows, cell_w: f32::from(cell_w), cell_h: f32::from(line_h) });

    let term = session_term.lock();
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let colors = content.colors;
    let selection = content.selection;
    let default_bg = c(theme::BG);

    let mut frame = Frame { backgrounds: vec![], text: vec![], cursor: vec![], link: vec![], line_h, hitbox };
    let cell_x = |col: usize| origin.x + cell_w * col as f32;
    let row_y = |row: i32| origin.y + line_h * row as f32;

    // Runs of same-styled text on one row: (row, start column, text, style, wide).
    let mut runs: Vec<(i32, usize, String, Style)> = vec![];
    let mut bg_run: Option<(i32, usize, usize, Hsla)> = None;
    let flush_bg = |bg_run: &mut Option<(i32, usize, usize, Hsla)>, frame: &mut Frame| {
        if let Some((row, start, end, color)) = bg_run.take() {
            let b = Bounds::new(point(cell_x(start), row_y(row)), size(cell_w * (end - start) as f32, line_h));
            frame.backgrounds.push((b, color));
        }
    };

    for indexed in content.display_iter {
        let cell = indexed.cell;
        let row = indexed.point.line.0 + offset;
        let col = indexed.point.column.0;
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let mut fg = resolve(cell.fg, colors);
        let mut bg = resolve(cell.bg, colors);
        let mut has_bg = !matches!(cell.bg, Color::Named(NamedColor::Background));
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
            has_bg = true;
        }
        if cell.flags.contains(Flags::DIM) {
            fg.a *= 0.66;
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = if has_bg { bg } else { default_bg };
        }
        if selection.is_some_and(|s| s.contains(indexed.point)) {
            bg = ca(theme::SELECTION, 0.85);
            has_bg = true;
        }
        let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };

        // Background rectangles, merged across neighbouring cells.
        match (&mut bg_run, has_bg) {
            (Some((r, _, end, color)), true) if *r == row && *end == col && *color == bg => *end = col + width,
            (_, true) => {
                flush_bg(&mut bg_run, &mut frame);
                bg_run = Some((row, col, col + width, bg));
            }
            (_, false) => flush_bg(&mut bg_run, &mut frame),
        }

        let style = Style {
            fg,
            bold: cell.flags.contains(Flags::BOLD),
            italic: cell.flags.contains(Flags::ITALIC),
            underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
            strike: cell.flags.contains(Flags::STRIKEOUT),
        };
        let mut ch = String::new();
        ch.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            ch.extend(extra);
        }
        // Wide characters get their own run so the text after them stays on the grid.
        let continues = runs
            .last()
            .is_some_and(|(r, start, text, s)| *r == row && *s == style && width == 1 && start + text.chars().count() == col && !text.ends_with(is_wide));
        if continues {
            runs.last_mut().unwrap().2.push_str(&ch);
        } else {
            runs.push((row, col, ch, style));
        }
    }
    flush_bg(&mut bg_run, &mut frame);

    for (row, col, text, style) in runs {
        let trimmed = text.trim_end();
        if trimmed.is_empty() && !style.underline && !style.strike {
            continue;
        }
        let text: SharedString = if style.underline || style.strike { text.into() } else { trimmed.to_string().into() };
        let mut f = base.clone();
        if style.bold {
            f.weight = FontWeight::BOLD;
        }
        if style.italic {
            f.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: text.len(),
            font: f,
            color: style.fg,
            background_color: None,
            underline: style.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(style.fg), wavy: false }),
            strikethrough: style.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(style.fg) }),
        };
        let line = window.text_system().shape_line(text, font_size, &[run], None);
        frame.text.push(TextPiece { origin: point(cell_x(col), row_y(row)), line });
    }

    // Cursor: a steady bar (or the shape the program asked for); hollow when unfocused.
    let cur = content.cursor;
    let row = cur.point.line.0 + offset;
    if cur.shape != CursorShape::Hidden && row >= 0 && (row as usize) < term.screen_lines() {
        let x = cell_x(cur.point.column.0);
        let y = row_y(row);
        let amber = c(theme::AMBER);
        let cell = Bounds::new(point(x, y), size(cell_w, line_h));
        if !focused {
            let t = px(1.);
            frame.cursor.push((Bounds::new(cell.origin, size(cell_w, t)), amber));
            frame.cursor.push((Bounds::new(point(x, y + line_h - t), size(cell_w, t)), amber));
            frame.cursor.push((Bounds::new(cell.origin, size(t, line_h)), amber));
            frame.cursor.push((Bounds::new(point(x + cell_w - t, y), size(t, line_h)), amber));
        } else {
            match cur.shape {
                CursorShape::Block => frame.cursor.push((cell, ca(theme::AMBER, 0.55))),
                CursorShape::Underline => frame.cursor.push((Bounds::new(point(x, y + line_h - px(2.)), size(cell_w, px(2.))), amber)),
                _ => frame.cursor.push((Bounds::new(cell.origin, size(px(2.), line_h)), amber)),
            }
        }
    }
    frame
}

fn is_wide(c: char) -> bool {
    // CJK, emoji and other double-width characters.
    let cp = c as u32;
    (0x1100..=0x115f).contains(&cp)
        || (0x2e80..=0xa4cf).contains(&cp)
        || (0xac00..=0xd7a3).contains(&cp)
        || (0xf900..=0xfaff).contains(&cp)
        || (0xfe30..=0xfe4f).contains(&cp)
        || (0xff00..=0xff60).contains(&cp)
        || (0x1f300..=0x1faff).contains(&cp)
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (family, font_size) = {
            let s = cx.global::<Settings>();
            (s.mono_family.clone(), s.font_size)
        };
        let focused = self.focus.is_focused(window);
        let suggestions = if focused { self.render_suggestions(family.clone(), font_size, cx) } else { None };
        let body = if let Some(err) = &self.error {
            div().p_4().text_color(c(theme::RED)).child(err.clone()).into_any_element()
        } else if let Some(session) = &self.session {
            let term = session.term.clone();
            let layout = self.layout.clone();
            let weak = cx.entity().downgrade();
            let drag = weak.clone();
            canvas(
                move |bounds, window, cx| {
                    let mut resize = |size: GridSize| {
                        let _ = weak.update(cx, |this, _| {
                            if let Some(s) = this.session.as_mut()
                                && s.size != size
                            {
                                s.resize(size);
                                // Lines rewrap, so where the command line started is lost.
                                this.prompt = None;
                                this.armed = false;
                                this.suggest = None;
                            }
                        });
                    };
                    let mut frame = build_frame(&term, bounds, family, px(font_size), focused, &layout, &mut resize, window);
                    frame.link = weak.update(cx, |this, cx| this.link_underline(&frame.hitbox.bounds, window, cx)).unwrap_or_default();
                    frame
                },
                move |_, frame, window, cx| {
                    for (b, color) in frame.backgrounds {
                        window.paint_quad(fill(b, color));
                    }
                    for piece in frame.text {
                        let _ = piece.line.paint(piece.origin, frame.line_h, TextAlign::Left, None, window, cx);
                    }
                    for (b, color) in frame.cursor {
                        window.paint_quad(fill(b, color));
                    }
                    if !frame.link.is_empty() {
                        window.set_cursor_style(CursorStyle::PointingHand, &frame.hitbox);
                    }
                    for line in frame.link {
                        window.paint_quad(fill(line, c(theme::BLUE)));
                    }
                    // A drag that started here is followed over the whole window and past its edges:
                    // the terminal's own handlers only hear the pointer while it is over the terminal.
                    let moved = drag.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = moved.update(cx, |this, cx| {
                                this.drag_move(e, window, cx);
                                this.hover_links(e.modifiers.platform, window, cx);
                            });
                        }
                    });
                    let released = drag.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = released.update(cx, |this, cx| this.mouse_up(e, window, cx));
                        }
                    });
                },
            )
            .size_full()
            .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .id(SharedString::from(format!("term-{}", self.state.id)))
            .key_context("Terminal")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(c(theme::BG))
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::clear_action))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::hover_move))
            .on_scroll(cx.listener(Self::scroll))
            .drag_over::<DraggedPath>(|s, _, _, _| s.bg(c(theme::HOVER)))
            .on_drop(cx.listener(|this, p: &DraggedPath, window, cx| this.drop_paths(std::slice::from_ref(&p.0), window, cx)))
            .on_drop(cx.listener(|this, p: &ExternalPaths, window, cx| this.drop_paths(p.paths(), window, cx)))
            .child(body)
            .children(suggestions)
            .children(ui::drop_light(cx))
            .child(bindings::layer(Scope::Terminal, {
                let focus = self.focus.clone();
                move |window, cx| window.focus(&focus, cx)
            }))
    }
}
