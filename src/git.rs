//! Reading git: repository root and branch for a folder, `git status`, and diffs.
//! Read-only calls set GIT_OPTIONAL_LOCKS=0 so they never block a commit running in a terminal.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Unchanged,
    Modified,
    TypeChanged,
    Added,
    Deleted,
    Renamed,
    Copied,
    Conflict,
    Untracked,
}

impl Code {
    fn from_char(c: char) -> Self {
        match c {
            'M' => Code::Modified,
            'T' => Code::TypeChanged,
            'A' => Code::Added,
            'D' => Code::Deleted,
            'R' => Code::Renamed,
            'C' => Code::Copied,
            'U' => Code::Conflict,
            '?' => Code::Untracked,
            _ => Code::Unchanged,
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Code::Modified | Code::TypeChanged => "M",
            Code::Added => "A",
            Code::Deleted => "D",
            Code::Renamed => "R",
            Code::Copied => "C",
            Code::Conflict => "U",
            Code::Untracked => "N",
            Code::Unchanged => " ",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Code::Modified => "Modified",
            Code::TypeChanged => "Type changed",
            Code::Added => "Added",
            Code::Deleted => "Deleted",
            Code::Renamed => "Renamed",
            Code::Copied => "Copied",
            Code::Conflict => "Conflict",
            Code::Untracked => "New file",
            Code::Unchanged => "Unchanged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Tracked,
    Untracked,
    Conflict,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileStatus {
    /// Relative to the repository root, with forward slashes.
    pub path: String,
    pub orig_path: Option<String>,
    pub index: Code,
    pub worktree: Code,
    pub kind: Kind,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub detached: bool,
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<FileStatus>,
}

/// Parse `git status --porcelain=v2 --branch -z`. Records are NUL-separated; a rename or copy
/// record ('2') is followed by its original path.
pub fn parse_porcelain_v2(output: &str, root: &Path) -> Status {
    let mut s = Status { root: root.to_path_buf(), ..Default::default() };
    let mut records = output.split('\0');
    while let Some(rec) = records.next() {
        if rec.is_empty() {
            continue;
        }
        if let Some(header) = rec.strip_prefix("# ") {
            let (key, val) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" => s.commit = (val != "(initial)").then(|| val.to_string()),
                "branch.head" if val == "(detached)" => s.detached = true,
                "branch.head" => s.branch = Some(val.to_string()),
                "branch.upstream" => s.upstream = Some(val.to_string()),
                "branch.ab" => {
                    let mut it = val.split(' ');
                    s.ahead = it.next().and_then(|a| a.strip_prefix('+')).and_then(|n| n.parse().ok()).unwrap_or(0);
                    s.behind = it.next().and_then(|b| b.strip_prefix('-')).and_then(|n| n.parse().ok()).unwrap_or(0);
                }
                _ => {}
            }
            continue;
        }
        let fields: Vec<&str> = rec.split(' ').collect();
        let xy = |i: usize| -> (Code, Code) {
            let mut c = fields.get(i).copied().unwrap_or("..").chars();
            (Code::from_char(c.next().unwrap_or('.')), Code::from_char(c.next().unwrap_or('.')))
        };
        let rest = |from: usize| fields.get(from..).map(|f| f.join(" ")).unwrap_or_default();
        match rec.as_bytes()[0] {
            b'1' => {
                let (index, worktree) = xy(1);
                s.files.push(FileStatus { path: rest(8), orig_path: None, index, worktree, kind: Kind::Tracked });
            }
            b'2' => {
                let (index, worktree) = xy(1);
                let orig = records.next().map(str::to_string);
                s.files.push(FileStatus { path: rest(9), orig_path: orig, index, worktree, kind: Kind::Tracked });
            }
            b'u' => {
                let (index, worktree) = xy(1);
                s.files.push(FileStatus { path: rest(10), orig_path: None, index, worktree, kind: Kind::Conflict });
            }
            b'?' => s.files.push(FileStatus {
                path: rec[2..].to_string(),
                orig_path: None,
                index: Code::Untracked,
                worktree: Code::Untracked,
                kind: Kind::Untracked,
            }),
            _ => {} // '!' ignored files
        }
    }
    s
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).env("GIT_OPTIONAL_LOCKS", "0").env("LC_ALL", "C");
    c
}

/// Repository root and branch (or short commit when detached), in one call.
pub fn head(dir: &Path) -> (Option<PathBuf>, Option<String>) {
    let Ok(out) = git(dir).args(["rev-parse", "--show-toplevel", "--abbrev-ref", "HEAD"]).output() else {
        return (None, None);
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let root = lines.next().filter(|l| l.starts_with('/')).map(PathBuf::from);
    let Some(root) = root else { return (None, None) };
    if !out.status.success() {
        return (Some(root), None); // a new repository has no commits yet
    }
    match lines.next() {
        Some(name) if !name.is_empty() && name != "HEAD" => (Some(root), Some(name.to_string())),
        _ => {
            let sha = git(dir).args(["rev-parse", "--short", "HEAD"]).output().ok();
            let sha = sha.filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            (Some(root), sha)
        }
    }
}

/// The repository's branch and changed files. The files come in path order (git lists new files
/// after the others): the Git panel shows them so, and a folder's files are one run of them.
pub fn status(root: &Path) -> Option<Status> {
    let out = git(root).args(["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"]).output().ok()?;
    out.status.success().then(|| {
        let mut status = parse_porcelain_v2(&String::from_utf8_lossy(&out.stdout), root);
        status.files.sort_by(|a, b| a.path.cmp(&b.path));
        status
    })
}

/// The files in a folder (`dir`, without a slash at its end), of files in path order.
pub fn files_in<'a>(files: &'a [FileStatus], dir: &str) -> &'a [FileStatus] {
    let prefix = format!("{dir}/");
    let from = files.partition_point(|f| f.path.as_str() < prefix.as_str());
    let inside = &files[from..];
    &inside[..inside.partition_point(|f| f.path.starts_with(&prefix))]
}

/// Which two versions of a file a diff compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffBase {
    /// The working tree against the index: changes not staged yet.
    Unstaged,
    /// The index against the last commit: staged changes.
    Staged,
    /// The working tree against the last commit: staged and unstaged changes together.
    All,
}

/// Unified diff for one file.
pub fn diff(root: &Path, file: &FileStatus, base: DiffBase) -> Option<String> {
    let run = |base: DiffBase| {
        let mut c = git(root);
        c.args(["diff", "--no-color", "--no-ext-diff", "-M"]);
        match base {
            DiffBase::Unstaged => {}
            DiffBase::Staged => {
                c.arg("--cached");
            }
            DiffBase::All => {
                c.arg("HEAD");
            }
        }
        c.arg("--");
        if let Some(orig) = &file.orig_path {
            c.arg(orig);
        }
        c.arg(&file.path);
        let out = c.output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // A repository without commits has no HEAD: everything in it is staged.
    run(base).or_else(|| (base == DiffBase::All).then(|| run(DiffBase::Staged)).flatten())
}

// ---------- changing the repository ----------

/// Commands that change a repository run one at a time, so two quick clicks never race for git's
/// index lock.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A git command that changes the repository. It never asks for input (a push that needs a
/// password fails instead of waiting for one). On failure, git's message.
fn run(root: &Path, args: &[&str], paths: &[&str]) -> Result<String, String> {
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut c = Command::new("git");
    c.arg("-C").arg(root).env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").args(args);
    if !paths.is_empty() {
        c.arg("--").args(paths);
    }
    let out = c.output().map_err(|e| format!("Couldn't run git: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Hooks and "nothing to commit" write to stdout.
    let lines: Vec<&str> = stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("hint:")).collect();
    Err(if lines.is_empty() { format!("git {} failed.", args.first().unwrap_or(&"")) } else { lines.join("\n") })
}

/// Repositories whose remote branches a fetch, pull or push is moving now. git refuses to move a
/// branch another git is moving, so a pull or push waits for a fetch of its repository, while other
/// repositories fetch at the same time.
static REMOTE_BUSY: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
static REMOTE_FREE: std::sync::Condvar = std::sync::Condvar::new();

/// Holds a repository in REMOTE_BUSY until dropped.
struct RemoteTurn(PathBuf);

impl RemoteTurn {
    fn wait(root: &Path) -> Self {
        let mut busy = REMOTE_BUSY.lock().unwrap_or_else(|e| e.into_inner());
        while busy.iter().any(|r| r == root) {
            busy = REMOTE_FREE.wait(busy).unwrap_or_else(|e| e.into_inner());
        }
        busy.push(root.to_path_buf());
        RemoteTurn(root.to_path_buf())
    }
}

impl Drop for RemoteTurn {
    fn drop(&mut self) {
        REMOTE_BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|r| *r != self.0);
        REMOTE_FREE.notify_all();
    }
}

/// Every path a change touches: a rename also touches the old name.
fn paths_of(files: &[FileStatus]) -> Vec<&str> {
    let mut out = vec![];
    for f in files {
        out.extend(f.orig_path.as_deref());
        out.push(f.path.as_str());
    }
    out
}

/// Stage files: new, changed and deleted ones alike (`git add -A`).
pub fn stage(root: &Path, files: &[FileStatus]) -> Result<(), String> {
    run(root, &["add", "-A"], &paths_of(files)).map(drop)
}

pub fn stage_all(root: &Path) -> Result<(), String> {
    run(root, &["add", "-A"], &[]).map(drop)
}

/// Take files out of the next commit; their changes stay in the working tree.
pub fn unstage(root: &Path, files: &[FileStatus]) -> Result<(), String> {
    run(root, &["reset", "-q"], &paths_of(files)).map(drop)
}

pub fn unstage_all(root: &Path) -> Result<(), String> {
    run(root, &["reset", "-q"], &[]).map(drop)
}

/// Throw away a file's changes, staged and not, so it matches the last commit again. A file the
/// last commit does not have (new, or added) is deleted.
pub fn discard(root: &Path, file: &FileStatus, has_commits: bool) -> Result<(), String> {
    let delete = || match std::fs::remove_file(root.join(&file.path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Couldn't delete {}: {e}", file.path)),
        _ => Ok(()),
    };
    if file.kind == Kind::Untracked {
        return delete();
    }
    if !has_commits {
        run(root, &["rm", "-q", "--cached", "-f"], &[file.path.as_str()])?;
        return delete();
    }
    // Without --overlay, a path the last commit lacks is removed from the index and the disk.
    run(root, &["restore", "--source=HEAD", "--staged", "--worktree"], &paths_of(std::slice::from_ref(file))).map(drop)
}

/// Throw away the changes to several files (a folder's) as `discard` does for one: one `git restore`
/// for the files the last commit has, and new files deleted.
pub fn discard_many(root: &Path, files: &[FileStatus], has_commits: bool) -> Result<(), String> {
    if !has_commits {
        return files.iter().try_for_each(|f| discard(root, f, false));
    }
    let (new, tracked): (Vec<FileStatus>, Vec<FileStatus>) = files.iter().cloned().partition(|f| f.kind == Kind::Untracked);
    if !tracked.is_empty() {
        run(root, &["restore", "--source=HEAD", "--staged", "--worktree"], &paths_of(&tracked))?;
    }
    new.iter().try_for_each(|f| discard(root, f, true))
}

/// The checked-out branch's upstream, such as `origin/main`, or None when it has none.
fn upstream(root: &Path) -> Option<String> {
    run(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], &[]).ok().map(|s| s.trim().to_string()).filter(|u| !u.is_empty())
}

fn head_commit(root: &Path) -> Option<String> {
    run(root, &["rev-parse", "-q", "--verify", "HEAD"], &[]).ok().map(|s| s.trim().to_string())
}

/// Pull the checked-out branch from its upstream: fetch, then merge or rebase as the user's git is
/// set up to. Returns what happened, such as "Pulled 2 commits from origin/main."
pub fn pull(root: &Path) -> Result<String, String> {
    let up = upstream(root).ok_or("This branch doesn't track a remote branch yet. Push it first, then you can pull.")?;
    let _turn = RemoteTurn::wait(root);
    let before = head_commit(root);
    if let Err(e) = run(root, &["pull", "--no-edit"], &[]) {
        let unmerged = run(root, &["diff", "--name-only", "--diff-filter=U"], &[]).unwrap_or_default();
        let n = unmerged.lines().filter(|l| !l.trim().is_empty()).count();
        if n > 0 {
            // --git-path answers relative to the repository, or absolute in a worktree.
            let rebasing =
                ["rebase-merge", "rebase-apply"].iter().any(|d| run(root, &["rev-parse", "--git-path", d], &[]).is_ok_and(|p| root.join(p.trim()).exists()));
            let finish = if rebasing { "git rebase --continue" } else { "git commit" };
            return Err(format!(
                "The pull from {up} stopped on conflicts in {n} file{} (marked ! in the list). Fix and stage them, then run {finish} in a terminal.",
                plural(n)
            ));
        }
        if e.contains("divergent") || e.contains("reconcile") || e.contains("Not possible to fast-forward") {
            return Err(format!(
                "Your branch and {up} have both changed. Run git pull --rebase or git pull --no-rebase in a terminal to choose how to combine them."
            ));
        }
        return Err(e);
    }
    let after = head_commit(root);
    let n = match (&before, &after) {
        (Some(b), Some(a)) if a != b => run(root, &["rev-list", "--count", &format!("{b}..{a}")], &[]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0),
        (None, Some(_)) => 1,
        _ => 0,
    };
    Ok(if n == 0 { format!("Already up to date with {up}.") } else { format!("Pulled {n} commit{} from {up}.", plural(n)) })
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Commit what is staged; with `all`, stage every change first. Returns git's one-line summary.
pub fn commit(root: &Path, message: &str, all: bool) -> Result<String, String> {
    if all {
        stage_all(root)?;
    }
    let out = run(root, &["commit", "-m", message], &[])?;
    Ok(out.lines().next().unwrap_or("").trim().to_string())
}

/// Longest a fetch may take before it is stopped: the remote can't be reached for now. A pull or
/// push of the same repository waits for it, so it must end.
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Fetch the checked-out branch's remote, so the commits to pull and to push are counted against
/// what it has now. Returns whether it moved anything: git names each branch it moves and says
/// nothing otherwise, so the caller reads the repository again only then. It never asks for a
/// password. It doesn't take `CHANGING`: it can wait seconds on the network, and staging or
/// committing meanwhile is safe since it only moves remote branches.
pub fn fetch(root: &Path) -> Result<bool, String> {
    use std::io::Read;
    use std::process::Stdio;
    let _turn = RemoteTurn::wait(root);
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("fetch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    // What git says arrives once it closes stderr, which it does as it ends; reading it on another
    // thread lets this one give up after FETCH_TIMEOUT.
    let mut stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new().name("git-fetch".into()).spawn(move || {
        let mut text = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut text);
        }
        let _ = tx.send(text);
    });
    let text = match reader {
        Ok(_) => rx.recv_timeout(FETCH_TIMEOUT).ok(),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Couldn't run git: {e}"));
        }
    };
    let Some(text) = text else {
        // Still running: stop it. Already ended (something it started kept stderr open): go by how.
        if !matches!(child.try_wait(), Ok(Some(s)) if s.success()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("The remote didn't answer within {} seconds.", FETCH_TIMEOUT.as_secs()));
        }
        return Ok(true);
    };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("hint:")).collect();
    if child.wait().is_ok_and(|s| s.success()) {
        return Ok(!lines.is_empty());
    }
    Err(if lines.is_empty() { "git fetch failed.".to_string() } else { lines.join("\n") })
}

/// Push the checked-out branch. A branch without an upstream is pushed to `origin` (or the only
/// remote) and set to track it. Returns where it went, such as `origin/main`.
pub fn push(root: &Path) -> Result<String, String> {
    let _turn = RemoteTurn::wait(root);
    if let Some(up) = upstream(root) {
        run(root, &["push", "-q"], &[])?;
        return Ok(up);
    }
    let branch = run(root, &["symbolic-ref", "-q", "--short", "HEAD"], &[]).map_err(|_| "Check out a branch to push.".to_string())?;
    let branch = branch.trim();
    let remotes = run(root, &["remote"], &[])?;
    let remotes: Vec<&str> = remotes.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
    let remote = match remotes.iter().find(|r| **r == "origin").or(remotes.first()) {
        Some(r) => *r,
        None => return Err("This repository has no remote to push to. Add one with: git remote add origin <url>".into()),
    };
    run(root, &["push", "-q", "-u", remote, branch], &[])?;
    Ok(format!("{remote}/{branch}"))
}

// ---------- history ----------

/// A label on a commit: a local or remote branch, or a tag.
#[derive(Debug, Clone, PartialEq)]
pub enum RefLabel {
    /// A local branch; `head` when it is the checked-out one.
    Branch {
        name: String,
        head: bool,
    },
    Remote(String),
    Tag(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<RefLabel>,
    /// The checked-out commit (also when detached).
    pub is_head: bool,
    pub author: String,
    /// Seconds since the Unix epoch.
    pub time: i64,
    pub subject: String,
}

const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%D%x1f%an%x1f%at%x1f%s%x1e";

/// Parse `git log` output written with `LOG_FORMAT`.
pub fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            let mut f = rec.split('\x1f');
            let hash = f.next().filter(|h| !h.is_empty())?.to_string();
            let parents = f.next()?.split_whitespace().map(String::from).collect();
            let (refs, is_head) = parse_decorations(f.next()?);
            let author = f.next()?.to_string();
            let time = f.next()?.parse().unwrap_or(0);
            let subject = f.next().unwrap_or("").to_string();
            Some(Commit { hash, parents, refs, is_head, author, time, subject })
        })
        .collect()
}

/// Full decorations (`git log --decorate=full`), such as
/// `HEAD -> refs/heads/main, refs/remotes/origin/main, refs/remotes/origin/HEAD, tag: refs/tags/v1`,
/// into labels, and whether HEAD is here.
fn parse_decorations(d: &str) -> (Vec<RefLabel>, bool) {
    let mut refs = vec![];
    let mut head = false;
    for part in d.split(", ").map(str::trim).filter(|p| !p.is_empty()) {
        let (part, is_head) = match part.strip_prefix("HEAD -> ") {
            Some(rest) => (rest, true),
            None => (part, false),
        };
        head |= is_head || part == "HEAD";
        if let Some(name) = part.strip_prefix("refs/heads/") {
            refs.push(RefLabel::Branch { name: name.to_string(), head: is_head });
        } else if let Some(tag) = part.strip_prefix("tag: refs/tags/") {
            refs.push(RefLabel::Tag(tag.to_string()));
        } else if let Some(name) = part.strip_prefix("refs/remotes/") {
            // origin/HEAD only says which branch the remote defaults to.
            if !name.ends_with("/HEAD") {
                refs.push(RefLabel::Remote(name.to_string()));
            }
        }
    }
    // A remote branch at the same commit as its local branch adds nothing: keep the local one.
    let locals: Vec<String> = refs.iter().filter_map(|r| if let RefLabel::Branch { name, .. } = r { Some(name.clone()) } else { None }).collect();
    refs.retain(|r| !matches!(r, RefLabel::Remote(name) if name.split_once('/').is_some_and(|(_, b)| locals.iter().any(|l| l == b))));
    // The checked-out branch first, then other local branches, tags and remote branches.
    refs.sort_by_key(|r| match r {
        RefLabel::Branch { head: true, .. } => 0,
        RefLabel::Branch { .. } => 1,
        RefLabel::Tag(_) => 2,
        RefLabel::Remote(_) => 3,
    });
    (refs, head)
}

/// The newest `limit` commits of every branch, remote branch and tag (and a detached HEAD), newest
/// first, children before their parents.
pub fn log(root: &Path, limit: usize) -> Vec<Commit> {
    let n = format!("-n{limit}");
    let run = |head: bool| {
        let mut c = git(root);
        c.args(["log", "--topo-order", "--decorate=full", "--branches", "--remotes", "--tags", &n, LOG_FORMAT]);
        if head {
            c.arg("HEAD");
        }
        c.output().ok().filter(|o| o.status.success())
    };
    // HEAD fails in a repository without commits; then show what the branches have, if anything.
    let out = run(true).or_else(|| run(false));
    out.map(|o| parse_log(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// One line segment of the commit graph within a row. Columns are lanes; `y` is 0 at the top of the
/// row, 1 in the middle (where commits sit) and 2 at the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub from: (usize, u8),
    pub to: (usize, u8),
    pub color: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphRow {
    /// The lane the commit sits in, and its colour index.
    pub col: usize,
    pub color: usize,
    pub segments: Vec<Segment>,
    /// Lanes still running below this commit, with their colours (to draw under rows inserted after it).
    pub below: Vec<(usize, usize)>,
    pub width: usize,
}

/// Lays commits out in lanes: each lane waits for a commit; a commit takes the lane(s) waiting for
/// it, then its first parent continues in its lane and other parents get lanes of their own.
pub fn graph(commits: &[Commit]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<(String, usize)>> = vec![];
    let mut next_color = 0;
    let mut rows = Vec::with_capacity(commits.len());
    for c in commits {
        let mut segments = vec![];
        let mine: Vec<usize> = (0..lanes.len()).filter(|&i| lanes[i].as_ref().is_some_and(|(h, _)| *h == c.hash)).collect();
        let (col, color) = match mine.first() {
            Some(&i) => (i, lanes[i].as_ref().unwrap().1),
            None => {
                let i = lanes.iter().position(Option::is_none).unwrap_or(lanes.len());
                if i == lanes.len() {
                    lanes.push(None);
                }
                next_color += 1;
                (i, next_color - 1)
            }
        };
        // Lanes passing by, and lanes that end here.
        for (i, lane) in lanes.iter().enumerate() {
            match lane {
                Some((_, lc)) if mine.contains(&i) => segments.push(Segment { from: (i, 0), to: (col, 1), color: *lc }),
                Some((_, lc)) => segments.push(Segment { from: (i, 0), to: (i, 2), color: *lc }),
                None => {}
            }
        }
        for &i in &mine {
            lanes[i] = None;
        }
        for (k, p) in c.parents.iter().enumerate() {
            if k == 0 {
                lanes[col] = Some((p.clone(), color));
                segments.push(Segment { from: (col, 1), to: (col, 2), color });
                continue;
            }
            // A merge: join a lane already waiting for this parent, or start one.
            let target = match lanes.iter().position(|l| l.as_ref().is_some_and(|(h, _)| h == p)) {
                Some(j) => j,
                None => {
                    let j = lanes.iter().position(Option::is_none).unwrap_or(lanes.len());
                    if j == lanes.len() {
                        lanes.push(None);
                    }
                    lanes[j] = Some((p.clone(), next_color));
                    next_color += 1;
                    j
                }
            };
            let lc = lanes[target].as_ref().unwrap().1;
            segments.push(Segment { from: (col, 1), to: (target, 2), color: lc });
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        let below = lanes.iter().enumerate().filter_map(|(i, l)| l.as_ref().map(|(_, lc)| (i, *lc))).collect();
        let width = segments.iter().map(|s| s.from.0.max(s.to.0) + 1).max().unwrap_or(1).max(col + 1);
        rows.push(GraphRow { col, color, segments, below, width });
    }
    rows
}

/// Files a commit changed, compared with its first parent (everything, for the first commit).
pub fn commit_files(root: &Path, commit: &Commit) -> Vec<FileStatus> {
    let mut c = git(root);
    match commit.parents.first() {
        Some(parent) => c.args(["diff", "--name-status", "-z", "-M", parent, &commit.hash]),
        None => c.args(["diff-tree", "-r", "--root", "--no-commit-id", "--name-status", "-z", "-M", &commit.hash]),
    };
    let Some(out) = c.output().ok().filter(|o| o.status.success()) else { return vec![] };
    parse_name_status(&String::from_utf8_lossy(&out.stdout))
}

/// `git diff --name-status -z`: a status, then the path (two paths for renames and copies).
fn parse_name_status(out: &str) -> Vec<FileStatus> {
    let mut files = vec![];
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    while let Some(st) = it.next() {
        let code = Code::from_char(st.chars().next().unwrap_or('M'));
        let (orig_path, path) = if matches!(code, Code::Renamed | Code::Copied) {
            (it.next().map(String::from), it.next().unwrap_or_default().to_string())
        } else {
            (None, it.next().unwrap_or_default().to_string())
        };
        files.push(FileStatus { path, orig_path, index: code, worktree: Code::Unchanged, kind: Kind::Tracked });
    }
    files
}

/// Unified diff of one file in a commit, against the commit's first parent.
pub fn commit_diff(root: &Path, hash: &str, parent: Option<&str>, file: &FileStatus) -> Option<String> {
    let mut c = git(root);
    match parent {
        Some(p) => c.args(["diff", "--no-color", "--no-ext-diff", "-M", p, hash]),
        None => c.args(["show", "--no-color", "--no-ext-diff", "--format=", hash]),
    };
    c.arg("--");
    if let Some(orig) = &file.orig_path {
        c.arg(orig);
    }
    c.arg(&file.path);
    let out = c.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

// ---------- branches ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    /// `main`, or `origin/feature` for a remote branch.
    pub name: String,
    pub remote: bool,
    pub current: bool,
}

/// Local branches, then remote branches that have no local branch of the same name; each most
/// recently committed first.
pub fn branches(root: &Path) -> Vec<Branch> {
    let out =
        git(root).args(["for-each-ref", "--sort=-committerdate", "--format=%(refname)%00%(refname:short)%00%(HEAD)", "refs/heads", "refs/remotes"]).output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else { return vec![] };
    parse_branches(&String::from_utf8_lossy(&out.stdout))
}

fn parse_branches(out: &str) -> Vec<Branch> {
    let mut local = vec![];
    let mut remote = vec![];
    for line in out.lines() {
        let mut f = line.split('\0');
        let (Some(full), Some(short)) = (f.next(), f.next()) else { continue };
        let current = f.next() == Some("*");
        if full.starts_with("refs/heads/") {
            local.push(Branch { name: short.to_string(), remote: false, current });
        } else if full.starts_with("refs/remotes/") && !full.ends_with("/HEAD") && short.contains('/') {
            remote.push(Branch { name: short.to_string(), remote: true, current: false });
        }
    }
    remote.retain(|r| {
        let bare = r.name.split_once('/').map_or(r.name.as_str(), |(_, b)| b);
        !local.iter().any(|l| l.name == bare)
    });
    local.extend(remote);
    local
}

/// Switches to a branch; a remote branch gets a local branch that tracks it. On failure, git's
/// message.
pub fn switch(root: &Path, branch: &Branch) -> Result<(), String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(root).env("LC_ALL", "C");
    if branch.remote {
        let local = branch.name.split_once('/').map_or(branch.name.as_str(), |(_, b)| b);
        c.args(["switch", "-c", local, "--track", &branch.name]);
    } else {
        c.args(["switch", &branch.name]);
    }
    let out = c.output().map_err(|e| format!("Couldn't run git: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = msg.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    Err(if lines.is_empty() { "git couldn't switch branches.".to_string() } else { lines.join("\n") })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUL: &str = "\0";

    #[test]
    fn parses_branch_headers() {
        let out = ["# branch.oid 1234abcd", "# branch.head main", "# branch.upstream origin/main", "# branch.ab +2 -3", ""].join(NUL);
        let s = parse_porcelain_v2(&out, Path::new("/repo"));
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.commit.as_deref(), Some("1234abcd"));
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (2, 3));
        assert!(!s.detached);
    }

    #[test]
    fn handles_detached_and_initial() {
        let s = parse_porcelain_v2(&["# branch.oid (initial)", "# branch.head (detached)", ""].join(NUL), Path::new("/r"));
        assert_eq!(s.commit, None);
        assert_eq!(s.branch, None);
        assert!(s.detached);
    }

    #[test]
    fn parses_entries_with_spaces_renames_conflicts_untracked() {
        let out = [
            "# branch.head main",
            "1 .M N... 100644 100644 100644 abc abc src/app file.ts",
            "1 A. N... 000000 100644 100644 000 abc new.txt",
            "2 R. N... 100644 100644 100644 abc abc R100 docs/new name.md",
            "docs/old name.md",
            "u UU N... 100644 100644 100644 100644 a b c conflicted.ts",
            "? untracked dir/file.txt",
            "! ignored.log",
            "",
        ]
        .join(NUL);
        let s = parse_porcelain_v2(&out, Path::new("/r"));
        let got: Vec<_> = s.files.iter().map(|f| (f.path.as_str(), f.orig_path.as_deref(), f.index, f.worktree, f.kind)).collect();
        assert_eq!(
            got,
            vec![
                ("src/app file.ts", None, Code::Unchanged, Code::Modified, Kind::Tracked),
                ("new.txt", None, Code::Added, Code::Unchanged, Kind::Tracked),
                ("docs/new name.md", Some("docs/old name.md"), Code::Renamed, Code::Unchanged, Kind::Tracked),
                ("conflicted.ts", None, Code::Conflict, Code::Conflict, Kind::Conflict),
                ("untracked dir/file.txt", None, Code::Untracked, Code::Untracked, Kind::Untracked),
            ]
        );
    }

    #[test]
    fn a_folders_files_are_one_run_of_the_sorted_ones() {
        let file = |p: &str| FileStatus { path: p.into(), orig_path: None, index: Code::Unchanged, worktree: Code::Modified, kind: Kind::Tracked };
        // In path order: "src-old" and "src.rs" sort around "src/", and aren't in it.
        let files: Vec<FileStatus> =
            ["README.md", "src-old/a.rs", "src.rs", "src/a.rs", "src/ui/b.rs", "src/ui/c.rs", "src/z.rs", "srcs/a.rs", "tests/t.mjs"].map(file).into();
        assert!(files.is_sorted_by(|a, b| a.path <= b.path));
        let names = |dir: &str| files_in(&files, dir).iter().map(|f| f.path.as_str()).collect::<Vec<_>>();
        assert_eq!(names("src"), vec!["src/a.rs", "src/ui/b.rs", "src/ui/c.rs", "src/z.rs"]);
        assert_eq!(names("src/ui"), vec!["src/ui/b.rs", "src/ui/c.rs"]);
        assert_eq!(names("tests"), vec!["tests/t.mjs"]);
        assert!(names("docs").is_empty() && names("zzz").is_empty() && names("src/u").is_empty());
    }

    #[test]
    fn parses_log_records_and_labels() {
        let out = "a1\x1fb1 c1\x1frefs/remotes/origin/main, refs/remotes/origin/dev, HEAD -> refs/heads/main, refs/heads/feature/login, refs/remotes/origin/HEAD, tag: refs/tags/v1\x1fAda\x1f1700000000\x1fMerge feature\x1e\nb1\x1f\x1f\x1fBo\x1f1690000000\x1fFirst\x1e\n";
        let log = parse_log(out);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].parents, vec!["b1", "c1"]);
        assert!(log[0].is_head && !log[1].is_head);
        assert_eq!(
            log[0].refs,
            vec![
                RefLabel::Branch { name: "main".into(), head: true },
                RefLabel::Branch { name: "feature/login".into(), head: false },
                RefLabel::Tag("v1".into()),
                RefLabel::Remote("origin/dev".into()),
            ]
        );
        assert_eq!((log[1].subject.as_str(), log[1].author.as_str(), log[1].time), ("First", "Bo", 1690000000));
        assert!(parse_decorations("HEAD").1);
    }

    fn commit(hash: &str, parents: &[&str]) -> Commit {
        Commit {
            hash: hash.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: vec![],
            is_head: false,
            author: String::new(),
            time: 0,
            subject: String::new(),
        }
    }

    #[test]
    fn lays_out_a_branch_and_its_merge() {
        // m merges f into b; f and b both come from a.
        let log = [commit("m", &["b", "f"]), commit("f", &["a"]), commit("b", &["a"]), commit("a", &[])];
        let g = graph(&log);
        assert_eq!(g.iter().map(|r| r.col).collect::<Vec<_>>(), vec![0, 1, 0, 0]);
        // The merge sends a line to a new lane for f.
        assert!(g[0].segments.contains(&Segment { from: (0, 1), to: (1, 2), color: 1 }));
        // While f is drawn, the main lane passes by.
        assert!(g[1].segments.contains(&Segment { from: (0, 0), to: (0, 2), color: 0 }));
        // At a, both lanes come together.
        assert!(g[3].segments.contains(&Segment { from: (0, 0), to: (0, 1), color: 0 }));
        assert!(g[3].segments.contains(&Segment { from: (1, 0), to: (0, 1), color: 1 }));
        assert!(g[3].below.is_empty());
        assert_eq!(g[0].width, 2);
    }

    #[test]
    fn unrelated_tips_get_their_own_lanes() {
        let g = graph(&[commit("x", &["a"]), commit("y", &["a"]), commit("a", &[])]);
        assert_eq!((g[0].col, g[1].col, g[2].col), (0, 1, 0));
        assert_ne!(g[0].color, g[1].color);
        assert_eq!(g[1].below, vec![(0, 0), (1, 1)]);
    }

    #[test]
    fn parses_branches_and_hides_remotes_with_a_local_branch() {
        let out = "refs/heads/feature\0feature\0 \nrefs/heads/main\0main\0*\nrefs/remotes/origin/HEAD\0origin\0 \nrefs/remotes/origin/main\0origin/main\0 \nrefs/remotes/origin/fix\0origin/fix\0 \n";
        let b = parse_branches(out);
        assert_eq!(
            b,
            vec![
                Branch { name: "feature".into(), remote: false, current: false },
                Branch { name: "main".into(), remote: false, current: true },
                Branch { name: "origin/fix".into(), remote: true, current: false },
            ]
        );
    }

    #[test]
    fn parses_name_status_with_renames() {
        let f = parse_name_status("M\0src/a.rs\0R100\0old.rs\0new.rs\0A\0b c.txt\0");
        assert_eq!(
            f.iter().map(|f| (f.index, f.path.as_str(), f.orig_path.as_deref())).collect::<Vec<_>>(),
            vec![(Code::Modified, "src/a.rs", None), (Code::Renamed, "new.rs", Some("old.rs")), (Code::Added, "b c.txt", None),]
        );
    }

    /// Stage, unstage, discard and commit in a scratch repository.
    #[test]
    fn changes_a_repository() {
        let dir = std::env::temp_dir().join(format!("tern-git-ops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "git {args:?}");
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        sh(&["init", "-q", "-b", "main"]);
        sh(&["config", "user.email", "t@t"]);
        sh(&["config", "user.name", "T"]);
        write("a.txt", "one\n");
        write("old.txt", "keep\n");
        sh(&["add", "."]);
        sh(&["commit", "-q", "-m", "first"]);
        // A change, a new file, a rename and a staged new file.
        write("a.txt", "two\n");
        write("new.txt", "n\n");
        sh(&["mv", "old.txt", "moved.txt"]);
        write("added.txt", "x\n");
        sh(&["add", "added.txt"]);
        let file = |p: &str| status(&dir).unwrap().files.into_iter().find(|f| f.path == p).unwrap_or_else(|| panic!("{p} not changed"));

        stage(&dir, &[file("a.txt")]).unwrap();
        assert_eq!(file("a.txt").index, Code::Modified);
        unstage(&dir, &[file("a.txt")]).unwrap();
        assert_eq!((file("a.txt").index, file("a.txt").worktree), (Code::Unchanged, Code::Modified));
        assert!(diff(&dir, &file("a.txt"), DiffBase::All).unwrap().contains("+two"));

        discard(&dir, &file("a.txt"), true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
        discard(&dir, &file("moved.txt"), true).unwrap();
        assert!(dir.join("old.txt").exists() && !dir.join("moved.txt").exists(), "a discarded rename goes back to the old name");
        discard(&dir, &file("added.txt"), true).unwrap();
        assert!(!dir.join("added.txt").exists(), "a discarded added file is deleted");
        discard(&dir, &file("new.txt"), true).unwrap();
        assert!(!dir.join("new.txt").exists(), "a discarded new file is deleted");
        assert!(status(&dir).unwrap().files.is_empty());

        write("b.txt", "b\n");
        write("c.txt", "c\n");
        stage(&dir, &[file("b.txt")]).unwrap();
        super::commit(&dir, "only b", false).unwrap();
        assert_eq!(status(&dir).unwrap().files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["c.txt"], "only the staged file is committed");
        super::commit(&dir, "the rest", true).unwrap();
        assert!(status(&dir).unwrap().files.is_empty(), "committing all includes new files");
        assert!(super::commit(&dir, "nothing", true).is_err());
        assert!(push(&dir).unwrap_err().contains("no remote"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reverting a folder's files at once, and pulling: no upstream, up to date, new commits,
    /// branches that both changed, and a conflict.
    #[test]
    fn reverts_folders_and_pulls() {
        let base = std::env::temp_dir().join(format!("tern-git-pull-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, other, origin) = (base.join("work"), base.join("other"), base.join("origin.git"));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |at: &Path, args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.email=t@t", "-c", "user.name=T"]).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let write = |at: &Path, name: &str, text: &str| {
            std::fs::create_dir_all(at.join(name).parent().unwrap()).unwrap();
            std::fs::write(at.join(name), text).unwrap()
        };
        sh(&dir, &["init", "-q", "-b", "main"]);
        sh(&dir, &["config", "user.email", "t@t"]);
        sh(&dir, &["config", "user.name", "T"]);
        write(&dir, "src/a.txt", "a\n");
        write(&dir, "src/deep/b.txt", "b\n");
        write(&dir, "top.txt", "t\n");
        sh(&dir, &["add", "."]);
        sh(&dir, &["commit", "-q", "-m", "first"]);

        // A folder: a change, a staged change, a new file and a staged new file; outside it, a change.
        write(&dir, "src/a.txt", "a2\n");
        write(&dir, "src/deep/b.txt", "b2\n");
        sh(&dir, &["add", "src/deep/b.txt"]);
        write(&dir, "src/deep/new.txt", "n\n");
        write(&dir, "src/added.txt", "x\n");
        sh(&dir, &["add", "src/added.txt"]);
        write(&dir, "top.txt", "t2\n");
        let all = status(&dir).unwrap().files;
        let paths: Vec<&str> = all.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["src/a.txt", "src/added.txt", "src/deep/b.txt", "src/deep/new.txt", "top.txt"], "in path order, the new file among the others");
        let inside = files_in(&all, "src").to_vec();
        assert_eq!(inside.len(), 4);
        discard_many(&dir, &inside, true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("src/a.txt")).unwrap(), "a\n");
        assert_eq!(std::fs::read_to_string(dir.join("src/deep/b.txt")).unwrap(), "b\n", "a staged change is reverted too");
        assert!(!dir.join("src/deep/new.txt").exists() && !dir.join("src/added.txt").exists(), "new files in the folder are deleted");
        let left: Vec<String> = status(&dir).unwrap().files.into_iter().map(|f| f.path).collect();
        assert_eq!(left, vec!["top.txt"], "a change outside the folder is kept");
        sh(&dir, &["checkout", "-q", "--", "top.txt"]);

        assert!(pull(&dir).unwrap_err().contains("doesn't track"), "a branch with no upstream can't pull");
        sh(&base, &["clone", "-q", "--bare", dir.to_str().unwrap(), origin.to_str().unwrap()]);
        sh(&dir, &["remote", "add", "origin", origin.to_str().unwrap()]);
        sh(&dir, &["fetch", "-q", "origin"]);
        sh(&dir, &["branch", "-q", "-u", "origin/main"]);
        assert_eq!(pull(&dir).unwrap(), "Already up to date with origin/main.");

        // Two commits pushed from another clone.
        sh(&base, &["clone", "-q", origin.to_str().unwrap(), other.to_str().unwrap()]);
        write(&other, "top.txt", "theirs\n");
        sh(&other, &["commit", "-q", "-am", "theirs 1"]);
        sh(&other, &["commit", "-q", "--allow-empty", "-m", "theirs 2"]);
        sh(&other, &["push", "-q"]);
        assert_eq!(pull(&dir).unwrap(), "Pulled 2 commits from origin/main.");

        // Both sides change: with no pull.rebase or pull.ff set, git won't choose how to combine them.
        write(&other, "top.txt", "theirs again\n");
        sh(&other, &["commit", "-q", "-am", "theirs 3"]);
        sh(&other, &["push", "-q"]);
        write(&dir, "top.txt", "mine\n");
        sh(&dir, &["commit", "-q", "-am", "mine"]);
        // Set here, so your own git settings don't change what happens.
        sh(&dir, &["config", "pull.rebase", "false"]);
        sh(&dir, &["config", "pull.ff", "only"]);
        let err = pull(&dir).unwrap_err();
        assert!(err.contains("have both changed"), "divergent branches: {err}");

        // Allowed to merge, the same line changed on both sides conflicts.
        sh(&dir, &["config", "pull.ff", "true"]);
        let err = pull(&dir).unwrap_err();
        assert!(err.contains("conflicts in 1 file") && err.contains("git commit"), "a conflict: {err}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A fetch counts what the remote has now as commits to pull, and says why when it can't reach it.
    #[test]
    fn fetches_what_the_remote_has() {
        let base = std::env::temp_dir().join(format!("tern-git-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, other, origin) = (base.join("work"), base.join("other"), base.join("origin.git"));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |at: &Path, args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.email=t@t", "-c", "user.name=T"]).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        sh(&dir, &["init", "-q", "-b", "main"]);
        sh(&dir, &["commit", "-q", "--allow-empty", "-m", "first"]);
        sh(&base, &["clone", "-q", "--bare", dir.to_str().unwrap(), origin.to_str().unwrap()]);
        sh(&dir, &["remote", "add", "origin", origin.to_str().unwrap()]);
        sh(&dir, &["fetch", "-q", "origin"]);
        sh(&dir, &["branch", "-q", "-u", "origin/main"]);
        sh(&base, &["clone", "-q", origin.to_str().unwrap(), other.to_str().unwrap()]);
        sh(&other, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        sh(&other, &["push", "-q"]);
        assert_eq!(status(&dir).unwrap().behind, 0, "without a fetch, the new commit isn't known yet");
        assert!(fetch(&dir).unwrap(), "a fetch that brings a commit says it moved something");
        let s = status(&dir).unwrap();
        assert_eq!((s.ahead, s.behind), (0, 1), "after a fetch it is one to pull");
        assert!(!fetch(&dir).unwrap(), "with nothing new on the remote, nothing moved");

        // A pull clicked while this repository fetches waits for the fetch rather than fail on its lock.
        let turn = RemoteTurn::wait(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        let at = dir.clone();
        std::thread::spawn(move || tx.send(pull(&at)));
        assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the pull waits");
        drop(turn);
        let pulled = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the pull goes on once the fetch is done");
        assert_eq!(pulled.unwrap(), "Pulled 1 commit from origin/main.");

        sh(&dir, &["remote", "set-url", "origin", base.join("gone.git").to_str().unwrap()]);
        let err = fetch(&dir).unwrap_err();
        assert!(err.contains("gone.git"), "an unreachable remote: {err}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Lane use on a real repository: TERN_GIT_DIR=… cargo test --release git::tests::lanes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lanes() {
        let dir = PathBuf::from(std::env::var("TERN_GIT_DIR").expect("TERN_GIT_DIR"));
        let log = log(&dir, 300);
        let g = graph(&log);
        let widest = g.iter().map(|r| r.width).max().unwrap_or(0);
        let past = g.iter().filter(|r| r.col >= 10).count();
        let head = g.iter().zip(&log).find(|(_, c)| c.is_head).map(|(r, _)| r.col);
        println!("{} commits, widest {widest} lanes, {past} commits in lane 10 or later, HEAD in lane {head:?}", log.len());
    }
}
