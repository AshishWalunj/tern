//! A shell running in a pseudo-terminal, parsed by alacritty's terminal engine.

pub mod complete;
pub mod keys;
pub mod links;
pub mod mouse;
pub mod status;
pub mod view;

use std::borrow::Cow;
use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// Lines of scrollback each terminal keeps.
pub const SCROLLBACK: usize = 5_000;

/// Forwards the engine's events (new output, title, exit…) to the view on the UI thread.
#[derive(Clone)]
pub struct Listener(UnboundedSender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let _ = self.0.unbounded_send(event);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: f32,
    pub cell_h: f32,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

impl GridSize {
    pub fn window_size(&self) -> WindowSize {
        WindowSize { num_lines: self.rows, num_cols: self.cols, cell_width: self.cell_w as u16, cell_height: self.cell_h as u16 }
    }
}

pub fn default_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| Path::new(s).exists()).unwrap_or_else(|| "/bin/zsh".into())
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    pub shell_pid: u32,
    /// A duplicate of the pty's controlling side, to ask which program is in the foreground.
    controller: OwnedFd,
    shell_name: String,
    pub size: GridSize,
    /// What the program last said it is doing.
    pub news: status::News,
}

pub struct Spawned {
    pub session: Session,
    pub events: UnboundedReceiver<Event>,
    pub started_in: PathBuf,
    /// The saved folder, when it no longer exists and the shell started at home instead.
    pub missing: Option<PathBuf>,
}

impl Session {
    pub fn spawn(cwd: &Path, size: GridSize, cli_dir: Option<&Path>) -> anyhow::Result<Spawned> {
        let (started_in, missing) = if cwd.is_dir() { (cwd.to_path_buf(), None) } else { (crate::paths::home(), Some(cwd.to_path_buf())) };
        let shell = default_shell();
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "Tern".to_string());
        env.insert("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string());
        env.insert("TERN_SOCKET".to_string(), crate::control::socket_path().display().to_string());
        if std::env::var_os("LANG").is_none() {
            env.insert("LANG".to_string(), "en_US.UTF-8".to_string());
        }
        if let Some(dir) = cli_dir {
            let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
            env.insert("PATH".to_string(), format!("{path}:{}", dir.display()));
        }
        let options = tty::Options {
            // A login shell, like Terminal.app, so profiles and PATH are set up.
            shell: Some(tty::Shell::new(shell.clone(), vec!["-l".to_string()])),
            working_directory: Some(started_in.clone()),
            drain_on_exit: false,
            env,
        };
        let pty = tty::new(&options, size.window_size(), 0)?;
        let shell_pid = pty.child().id();
        let controller: OwnedFd = pty.file().try_clone()?.into();
        let (tx, rx) = unbounded();
        let listener = Listener(tx);
        let config = Config {
            scrolling_history: SCROLLBACK,
            // A steady bar: blinking costs CPU and memory (measured in the Electron version).
            default_cursor_style: CursorStyle { shape: CursorShape::Beam, blinking: false },
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let news = status::News::default();
        let pty = status::ReportingPty::new(pty, news.clone(), listener.clone());
        let event_loop = EventLoop::new(term.clone(), listener, pty, false, false)?;
        let sender = event_loop.channel();
        // The thread ends, and the shell is hung up, when the session is dropped.
        let _ = event_loop.spawn();
        let shell_name = crate::paths::file_name(Path::new(&shell));
        Ok(Spawned { session: Session { term, sender, shell_pid, controller, shell_name, size, news }, events: rx, started_in, missing })
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.sender.send(Msg::Input(bytes));
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.window_size()));
    }

    /// The shell's current folder.
    pub fn cwd(&self) -> Option<PathBuf> {
        crate::procinfo::cwd(self.shell_pid)
    }

    /// The program running in the foreground, or None when the shell is at its prompt.
    pub fn foreground(&self) -> Option<String> {
        let name = crate::procinfo::process_name(crate::procinfo::foreground_group(self.controller.as_raw_fd())?)?;
        let name = name.trim_start_matches('-').to_string();
        (name != self.shell_name && name != "login").then_some(name)
    }

    /// Whether what is typed reaches a program rather than a shell's prompt. Unlike `foreground`, this sees a
    /// program run by a script in the shell's own language, whose group is named after the shell.
    pub fn runs_program(&self) -> bool {
        let other = |group| group != self.shell_pid && crate::procinfo::group_names(group).iter().any(|n| n.trim_start_matches('-') != self.shell_name);
        self.foreground().is_some() || crate::procinfo::foreground_group(self.controller.as_raw_fd()).is_some_and(other)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}
