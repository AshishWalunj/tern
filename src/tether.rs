//! Remote access through Tether, a separate program that serves this Mac to a phone
//! (https://tether.ahabyte.com/about). Tern installs it with Homebrew, runs its `tether` command to
//! start and stop it, and reads what it says about itself: the state file it keeps in ~/.tether and
//! its own server on this Mac. Nothing of it runs inside Tern, and it keeps running when Tern quits.
//!
//! macOS only for now: Homebrew, curl and the login shell.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, PipeReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::*;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::paths;

/// In full, so Homebrew finds its tap and trusts it without asking.
const FORMULA: &str = "Nirmitee-tech/tap/tether";
/// Where Homebrew puts programs (Apple silicon, Intel): an app opened from Finder doesn't have them on its PATH.
const BREW_BINS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
/// The app a phone opens, as Tether has it built in.
const APP: &str = "https://tether.ahabyte.com";
/// Lines of a command's output kept, to say why it failed.
const KEPT_LINES: usize = 60;
/// Lines of an error shown.
const ERROR_LINES: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Not looked yet.
    Looking,
    NoHomebrew,
    Missing,
    /// Installed and not running. `used`: it has run on this Mac before, so it starts the way it was set up then.
    Stopped {
        used: bool,
    },
    Running(Running),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    /// The Mac's name, as the phone shows it.
    pub name: String,
    /// None while Tether is getting a link.
    pub address: Option<Address>,
    /// On a Tether account, which is then the way to sign in.
    pub account: bool,
    /// What the first phone needs to create this Mac's login, until there is one.
    pub setup_code: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub host: String,
    /// Opens the Tether app for this Mac.
    pub link: String,
}

/// What Tern runs for you.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Task {
    Install,
    Start { account: bool },
    Stop,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub task: Task,
    /// While Tether waits for this Mac to be added to a Tether account.
    pub pairing: Option<Pairing>,
    /// The last line the command printed.
    pub line: String,
    /// The command's process group, to cancel it.
    group: Option<i32>,
    cancelled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pairing {
    pub link: String,
    pub code: String,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub task: Task,
    pub text: String,
}

#[derive(Clone)]
pub struct Tether {
    pub phase: Phase,
    /// Running, for the mark on the title bar's button: read when a window comes to the front, without
    /// the rest of `phase`, which is looked up only for the panel.
    pub on: bool,
    pub job: Option<Job>,
    pub failure: Option<Failure>,
    /// Counts looks, so one that began before something changed is dropped.
    looks: u64,
}

impl Global for Tether {}

pub fn init(cx: &mut App) {
    cx.set_global(Tether { phase: Phase::Looking, on: false, job: None, failure: None, looks: 0 });
    glance(cx);
    // Left alone, Tether would go on waiting for an approval that nobody can see being asked for.
    cx.on_app_quit(|cx| {
        cancel(cx);
        async {}
    })
    .detach();
}

/// See whether Tether runs, and nothing more.
pub fn glance(cx: &mut App) {
    let task = cx.background_spawn(async { home().and_then(|h| saved(&h)).is_some() });
    cx.spawn(async move |cx| {
        let on = task.await;
        cx.update(|cx| {
            if cx.global::<Tether>().on != on {
                cx.global_mut::<Tether>().on = on;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Find out everything the panel shows.
pub fn look(cx: &mut App) {
    let t = cx.global_mut::<Tether>();
    t.looks += 1;
    let seq = t.looks;
    let task = cx.background_spawn(async { find() });
    cx.spawn(async move |cx| {
        let phase = task.await;
        cx.update(|cx| {
            if cx.global::<Tether>().looks == seq {
                settle(phase, cx);
            }
        });
    })
    .detach();
}

fn settle(phase: Phase, cx: &mut App) {
    let t = cx.global_mut::<Tether>();
    let on = matches!(phase, Phase::Running(_));
    if t.phase != phase || t.on != on {
        t.phase = phase;
        t.on = on;
        cx.refresh_windows();
    }
}

/// Forget that the last command failed, and look again.
pub fn dismiss(cx: &mut App) {
    cx.global_mut::<Tether>().failure = None;
    cx.refresh_windows();
    look(cx);
}

// ---------- running commands ----------

enum News {
    Began(i32),
    Line(String),
    Ended(Result<(), String>, Phase),
}

/// Install, start or stop Tether. One at a time: while one runs, another is ignored.
pub fn run(task: Task, cx: &mut App) {
    let t = cx.global_mut::<Tether>();
    if t.job.is_some() {
        return;
    }
    t.failure = None;
    t.job = Some(Job { task, pairing: None, line: String::new(), group: None, cancelled: false });
    let fresh = t.phase == Phase::Stopped { used: false };
    cx.refresh_windows();
    let (tell, mut news) = unbounded();
    // A thread of its own: waiting for an approval can take minutes, which would hold up a shared one.
    let worker = std::thread::Builder::new().name("tether".into()).spawn({
        let tell = tell.clone();
        move || {
            let result = command(task, fresh).and_then(|command| follow(command, &tell));
            let _ = tell.unbounded_send(News::Ended(result, find()));
        }
    });
    if let Err(e) = worker {
        let _ = tell.unbounded_send(News::Ended(Err(e.to_string()), Phase::Looking));
    }
    cx.spawn(async move |cx| {
        while let Some(item) = news.next().await {
            let ended = matches!(item, News::Ended(..));
            cx.update(|cx| hear(task, item, cx));
            if ended {
                break;
            }
        }
    })
    .detach();
}

fn hear(task: Task, news: News, cx: &mut App) {
    let t = cx.global_mut::<Tether>();
    let Some(job) = &mut t.job else { return };
    match news {
        News::Began(group) => job.group = Some(group),
        News::Line(line) => {
            if let Some(pairing) = pairing(&line) {
                job.pairing = Some(pairing);
            } else if line.starts_with("Approved") {
                job.pairing = None;
            }
            job.line = line;
        }
        News::Ended(result, phase) => {
            let cancelled = job.cancelled;
            t.job = None;
            t.failure = result.err().filter(|_| !cancelled).map(|text| Failure { task, text });
            // A look that began before the command ended would bring back how things were.
            t.looks += 1;
            settle(phase, cx);
        }
    }
    cx.refresh_windows();
}

/// Stop waiting for this Mac to be added to a Tether account. Tether then changes nothing.
pub fn cancel(cx: &mut App) {
    let Some(job) = cx.global_mut::<Tether>().job.as_mut().filter(|j| j.pairing.is_some()) else { return };
    let Some(group) = job.group else { return };
    job.cancelled = true;
    // SAFETY: a plain system call; the group is the running command's own.
    unsafe { libc::kill(-group, libc::SIGTERM) };
}

fn command(task: Task, fresh: bool) -> Result<Command, String> {
    let tether = || tool("tether").ok_or("Tether isn't installed any more.");
    let mut command = match task {
        Task::Install => {
            let mut brew = Command::new(tool("brew").ok_or("Homebrew isn't installed any more.")?);
            brew.args(["install", FORMULA]).env("HOMEBREW_NO_ENV_HINTS", "1").env("PATH", search_path());
            brew
        }
        Task::Start { account: true } => in_login_shell(&tether()?, &["start", "--hosted"]),
        // Said outright on a new Mac; one set up before is left as it is.
        Task::Start { account: false } if fresh => in_login_shell(&tether()?, &["start", "--self-host"]),
        Task::Start { account: false } => in_login_shell(&tether()?, &["start"]),
        Task::Stop => in_login_shell(&tether()?, &["stop"]),
    };
    command.stdin(Stdio::null()).process_group(0);
    Ok(command)
}

/// `program` run by your login shell. Tether saves the PATH it is started with for its terminals, git
/// and cloudflared, and the one of an app opened from Finder is four folders long.
fn in_login_shell(program: &Path, args: &[&str]) -> Command {
    let shell = crate::terminal::default_shell();
    let mut command = match paths::file_name(Path::new(&shell)).as_str() {
        "zsh" | "bash" | "fish" | "sh" | "dash" | "ksh" => {
            let words: Vec<String> = std::iter::once(program.to_string_lossy().as_ref()).chain(args.iter().copied()).map(quoted).collect();
            let mut command = Command::new(&shell);
            command.args(["-l", "-c", &format!("exec {}", words.join(" "))]);
            command
        }
        // Other shells may not read a command line the same way.
        _ => {
            let mut command = Command::new(program);
            command.args(args);
            command
        }
    };
    command.env("PATH", search_path());
    command
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Run `command`, telling each line it prints, until it ends.
fn follow(mut command: Command, tell: &UnboundedSender<News>) -> Result<(), String> {
    let cant = |e: std::io::Error| format!("Couldn't run it: {e}");
    let (output, input) = std::io::pipe().map_err(cant)?;
    command.stdout(input.try_clone().map_err(cant)?).stderr(input);
    let mut child = command.spawn().map_err(cant)?;
    // It holds this end of the pipe, which would keep `output` from ever ending.
    drop(command);
    let _ = tell.unbounded_send(News::Began(child.id() as i32));
    let (lines, kept) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tether-output".into())
        .spawn({
            let tell = tell.clone();
            move || {
                let _ = lines.send(read_lines(output, |line| {
                    let _ = tell.unbounded_send(News::Line(line.to_string()));
                }));
            }
        })
        .map_err(cant)?;
    let status = child.wait().map_err(cant)?;
    if status.success() {
        return Ok(());
    }
    // Not for long: something started from a shell profile can hold the pipe open after the command has ended.
    let kept = kept.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    Err(reason(&kept).unwrap_or_else(|| format!("It failed ({status}).")))
}

/// The last lines of `output`, each also given to `each` as it comes. A progress bar redraws its line
/// with \r, so only what it shows last counts.
fn read_lines(output: PipeReader, each: impl Fn(&str)) -> Vec<String> {
    let mut kept = VecDeque::new();
    for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let Some(line) = line.split('\r').map(str::trim).rfind(|l| !l.is_empty()) else { continue };
        each(line);
        if kept.len() == KEPT_LINES {
            kept.pop_front();
        }
        kept.push_back(line.to_string());
    }
    kept.into()
}

/// Why a command failed, from what it printed: Tether's or Homebrew's error, else its last line.
fn reason(lines: &[String]) -> Option<String> {
    let error = |l: &str| l.strip_prefix("tether: ").or(l.strip_prefix("Error: ")).map(String::from);
    if let Some((at, first)) = lines.iter().enumerate().find_map(|(i, l)| Some((i, error(l)?))) {
        // Homebrew breaks a long error into lines.
        let rest = lines[at + 1..].iter().take(ERROR_LINES - 1).take_while(|l| !l.starts_with("==>") && error(l).is_none());
        let whole = rest.fold(first, |text, line| text + " " + line);
        let mut letters = whole.chars();
        return letters.next().map(|first| first.to_uppercase().chain(letters).collect());
    }
    // The log follows, which is too long and too technical to show here.
    if lines.iter().any(|l| l.starts_with("Tether didn't come up")) {
        return Some("Tether didn't start. Run tether logs in a terminal to see why.".into());
    }
    lines.last().cloned()
}

/// The link in a line Tether prints to add this Mac to an account:
/// `Open   https://tether.ahabyte.com/pair?code=ABCD-EFGH`.
fn pairing(line: &str) -> Option<Pairing> {
    let link = line.split_whitespace().find(|w| w.starts_with("https://") || w.starts_with("http://"))?;
    let (_, code) = link.split_once("/pair?code=")?;
    (!code.is_empty()).then(|| Pairing { link: link.to_string(), code: code.to_string() })
}

// ---------- what is on this Mac ----------

/// Tether's folder. In tests only the one they give, so they never read yours.
fn home() -> Option<PathBuf> {
    let given = std::env::var_os("TETHER_HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    given.or_else(|| (!crate::control::testing()).then(|| paths::home().join(".tether")))
}

/// Where `tether` and `brew` are looked for. TERN_TOOLS replaces it in tests, which have none without it,
/// so they never run yours.
fn search_path() -> String {
    if crate::control::testing() {
        let tools = std::env::var("TERN_TOOLS").unwrap_or_default();
        return format!("{tools}:/usr/bin:/bin");
    }
    let mut path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    for dir in BREW_BINS {
        if !path.split(':').any(|d| d == dir) {
            path = format!("{path}:{dir}");
        }
    }
    path
}

fn tool(name: &str) -> Option<PathBuf> {
    let runs = |p: &PathBuf| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    search_path().split(':').filter(|d| d.starts_with('/')).map(|d| Path::new(d).join(name)).find(runs)
}

fn find() -> Phase {
    let home = home();
    if let Some((home, saved)) = home.as_ref().and_then(|h| Some((h, saved(h)?))) {
        return Phase::Running(running(home, &saved));
    }
    if tool("tether").is_some() {
        return Phase::Stopped { used: home.is_some_and(|h| h.join("tether.db").exists()) };
    }
    if tool("brew").is_some() { Phase::Missing } else { Phase::NoHomebrew }
}

/// What a running Tether writes to run/state.json.
#[derive(Deserialize)]
struct Saved {
    pid: i32,
    addr: String,
    #[serde(default, rename = "publicUrl")]
    public_url: String,
}

/// The state file, when the Tether that wrote it still runs.
fn saved(home: &Path) -> Option<Saved> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(run_dir(home).join("state.json")).ok()?).ok()?;
    // SAFETY: a plain system call; signal 0 only asks whether the process is there. 0 and below mean groups.
    (saved.pid > 0 && unsafe { libc::kill(saved.pid, 0) } == 0).then_some(saved)
}

fn run_dir(home: &Path) -> PathBuf {
    home.join("run")
}

/// What Tether's server tells anyone who asks, before signing in.
#[derive(Default, Deserialize)]
struct About {
    #[serde(default)]
    host: String,
    #[serde(default, rename = "setupRequired")]
    setup_required: bool,
    #[serde(default)]
    hub: Value,
}

fn running(home: &Path, saved: &Saved) -> Running {
    let about = ask(&saved.addr).unwrap_or_default();
    let code = || std::fs::read_to_string(run_dir(home).join("setup-code")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Running {
        name: if about.host.is_empty() { "This Mac".into() } else { about.host },
        address: address(&saved.public_url),
        account: !about.hub.is_null(),
        setup_code: about.setup_required.then(code).flatten(),
    }
}

fn ask(addr: &str) -> Option<About> {
    let url = format!("http://{}/api/auth/state", local(addr));
    // Straight to this Mac, whatever proxy is set.
    let out = Command::new("/usr/bin/curl").args(["-fsS", "--noproxy", "*", "--max-time", "3", &url]).stdin(Stdio::null()).output().ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

/// A listening address as one to connect to: all interfaces is this Mac too.
fn local(addr: &str) -> String {
    match addr.rsplit_once(':') {
        Some(("" | "0.0.0.0" | "[::]", port)) => format!("127.0.0.1:{port}"),
        _ => addr.to_string(),
    }
}

/// The link a phone opens for a Mac at `public_url`, as `tether start` prints it.
fn address(public_url: &str) -> Option<Address> {
    let host = public_url.strip_prefix("https://")?.trim_end_matches('/');
    if host.is_empty() {
        return None;
    }
    let app = std::env::var("TETHER_APP_URL").unwrap_or_else(|_| APP.into());
    let query: String = url::form_urlencoded::byte_serialize(host.as_bytes()).collect();
    Some(Address { host: host.to_string(), link: format!("{}/?host={query}", app.trim_end_matches('/')) })
}

// ---------- following it ----------

/// Tells when Tether's state changes, for as long as it is kept: the panel keeps one while it shows.
pub struct Watch {
    pending: Arc<AtomicBool>,
    _watcher: RecommendedWatcher,
}

impl Watch {
    /// Ready for the next change. `signal` gets one message however much changes until then.
    pub fn take(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

/// None when Tether has never run here: there is nothing to watch yet.
pub fn watch(signal: UnboundedSender<()>) -> Option<Watch> {
    let dir = run_dir(&home()?).canonicalize().ok()?;
    let pending = Arc::new(AtomicBool::new(false));
    let mut watcher = notify::recommended_watcher({
        let pending = pending.clone();
        move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| !matches!(e.kind, EventKind::Access(_))) && !pending.swap(true, Ordering::AcqRel) {
                let _ = signal.unbounded_send(());
            }
        }
    })
    .ok()?;
    watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
    Some(Watch { pending, _watcher: watcher })
}

// ---------- tests ----------

pub fn test_state(cx: &App) -> Value {
    let t = cx.global::<Tether>();
    let (phase, running) = match &t.phase {
        Phase::Looking => ("looking", None),
        Phase::NoHomebrew => ("no homebrew", None),
        Phase::Missing => ("missing", None),
        Phase::Stopped { used: false } => ("new", None),
        Phase::Stopped { used: true } => ("stopped", None),
        Phase::Running(r) => ("running", Some(r)),
    };
    json!({
        "phase": phase, "on": t.on,
        "name": running.map(|r| &r.name), "account": running.map(|r| r.account), "setupCode": running.and_then(|r| r.setup_code.as_ref()),
        "link": running.and_then(|r| r.address.as_ref()).map(|a| &a.link),
        "job": t.job.as_ref().map(|j| format!("{:?}", j.task)), "line": t.job.as_ref().map(|j| &j.line),
        "pairing": t.job.as_ref().and_then(|j| j.pairing.as_ref()).map(|p| json!({"link": p.link, "code": p.code})),
        "failure": t.failure.as_ref().map(|f| &f.text),
    })
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use super::{Pairing, address, local, pairing, quoted, read_lines, reason, saved};
    use std::io::Write;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    #[test]
    fn says_why_a_command_failed() {
        let out = lines("Starting Tether...\ntether: cloudflared is needed for the public link. Install it: brew install cloudflared");
        assert_eq!(reason(&out).unwrap(), "Cloudflared is needed for the public link. Install it: brew install cloudflared");
        let out = lines("==> Fetching tether\nError: No available formula with the name \"tether\".\nPlease tap it and then try again.");
        assert_eq!(reason(&out).unwrap(), "No available formula with the name \"tether\". Please tap it and then try again.");
        let out = lines("Error: Your prefix is in the temporary directory, which Homebrew\nuses to store downloads.\n==> Cleaning up\nDone");
        assert_eq!(reason(&out).unwrap(), "Your prefix is in the temporary directory, which Homebrew uses to store downloads.", "Homebrew breaks its lines");
        let out = lines("Tether didn't come up. Last lines of /x/tether.log:\n2026/12/16 panic: something\ngoroutine 1");
        assert!(reason(&out).unwrap().contains("tether logs"), "the log itself stays out of the panel");
        assert_eq!(reason(&lines("one\ntwo")).unwrap(), "two");
        assert_eq!(reason(&[]), None);
    }

    #[test]
    fn finds_the_link_that_adds_a_mac_to_an_account() {
        let found = pairing("Open   https://tether.ahabyte.com/pair?code=ABCD-EFGH").unwrap();
        assert_eq!(found, Pairing { link: "https://tether.ahabyte.com/pair?code=ABCD-EFGH".into(), code: "ABCD-EFGH".into() });
        assert_eq!(pairing("Code   ABCD-EFGH   (expires in 15 minutes)"), None);
        assert_eq!(pairing("Waiting for https://a-b-c.trycloudflare.com to answer"), None);
    }

    #[test]
    fn makes_the_link_a_phone_opens() {
        let a = address("https://three-random-words.trycloudflare.com").unwrap();
        assert_eq!(a.host, "three-random-words.trycloudflare.com");
        assert!(a.link.ends_with("/?host=three-random-words.trycloudflare.com"), "{}", a.link);
        assert_eq!(address(""), None, "Tether is still getting a link");
        assert_eq!(address("http://insecure.example"), None);
    }

    #[test]
    fn reaches_tether_on_this_mac() {
        assert_eq!(local("127.0.0.1:7070"), "127.0.0.1:7070");
        assert_eq!(local("0.0.0.0:80"), "127.0.0.1:80");
        assert_eq!(local(":7070"), "127.0.0.1:7070");
        assert_eq!(local("[::]:7070"), "127.0.0.1:7070");
    }

    #[test]
    fn quotes_for_the_shell() {
        assert_eq!(quoted("/opt/homebrew/bin/tether"), "'/opt/homebrew/bin/tether'");
        assert_eq!(quoted("/it's here/tether"), r"'/it'\''s here/tether'");
    }

    #[test]
    fn reads_output_line_by_line() {
        let (output, mut input) = std::io::pipe().unwrap();
        input.write_all(b"==> Fetching\n\n 10%\r 50%\r100%\r\nlast, with no newline").unwrap();
        drop(input);
        let heard = std::cell::RefCell::new(vec![]);
        let kept = read_lines(output, |l| heard.borrow_mut().push(l.to_string()));
        assert_eq!(kept, ["==> Fetching", "100%", "last, with no newline"]);
        assert_eq!(*heard.borrow(), kept);
    }

    #[test]
    fn a_state_file_counts_only_while_its_tether_runs() {
        let home = std::env::temp_dir().join(format!("tern-tether-{}", std::process::id()));
        std::fs::create_dir_all(home.join("run")).unwrap();
        let write = |pid: i64| {
            std::fs::write(home.join("run/state.json"), format!(r#"{{"pid":{pid},"addr":"127.0.0.1:7070","publicUrl":"","startedAt":1}}"#)).unwrap();
        };
        assert!(saved(&home).is_none(), "no file");
        write(std::process::id() as i64);
        assert!(saved(&home).is_some());
        write(0);
        assert!(saved(&home).is_none(), "0 would ask about Tern's own group");
        write(-1);
        assert!(saved(&home).is_none(), "-1 would ask about every process");
        write(i32::MAX as i64);
        assert!(saved(&home).is_none(), "no such process");
        std::fs::write(home.join("run/state.json"), "{").unwrap();
        assert!(saved(&home).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}
