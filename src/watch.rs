//! Watches a repository for changes made by anything: an editor, an AI agent, a build, or a git
//! command in a terminal. Then the Git panel, open diffs and the file browser follow along without
//! a refresh. Each window has one FSEvents stream (inotify or ReadDirectoryChangesW elsewhere).
//! Paths .gitignore leaves out (target/, node_modules/) are dropped on the watcher's own thread, and
//! a burst of changes becomes one signal, so a build costs no refreshes and an idle repository
//! costs nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use futures::channel::mpsc::UnboundedSender;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

/// A file in the working tree changed.
pub const FILES: u8 = 1;
/// Git's own state changed: the index (staging), HEAD (the branch) or a ref (a commit, a fetch).
pub const GIT: u8 = 2;

pub struct RepoWatcher {
    /// The folder as given (before resolving symlinks), to compare with.
    pub root: PathBuf,
    pending: Arc<AtomicU8>,
    _watcher: RecommendedWatcher,
}

impl RepoWatcher {
    /// What changed (FILES and GIT bits) since the last call.
    pub fn take(&self) -> u8 {
        self.pending.swap(0, Ordering::AcqRel)
    }
}

/// Starts watching `root` recursively. `signal` gets one message when something changes after a
/// `take`, however much changes, so it never queues up.
pub fn watch(root: &Path, signal: UnboundedSender<()>) -> Option<RepoWatcher> {
    let real = root.canonicalize().ok()?;
    let pending = Arc::new(AtomicU8::new(0));
    let mut filter = Filter::new(real.clone());
    let p = pending.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        let bits = event.paths.iter().fold(0, |b, path| b | filter.classify(path));
        if bits != 0 && p.fetch_or(bits, Ordering::AcqRel) == 0 {
            let _ = signal.unbounded_send(());
        }
    })
    .ok()?;
    watcher.watch(&real, RecursiveMode::Recursive).ok()?;
    Some(RepoWatcher { root: root.to_path_buf(), pending, _watcher: watcher })
}

struct Filter {
    root: PathBuf,
    git_dir: PathBuf,
    ignore: Gitignore,
    global: Gitignore,
}

impl Filter {
    fn new(root: PathBuf) -> Self {
        let ignore = repo_ignore(&root);
        Filter { git_dir: root.join(".git"), ignore, global: Gitignore::global().0, root }
    }

    /// Which kind of change an event on `path` is, if any.
    fn classify(&mut self, path: &Path) -> u8 {
        if let Ok(rel) = path.strip_prefix(&self.git_dir) {
            return if is_git_state(rel) { GIT } else { 0 };
        }
        let Ok(rel) = path.strip_prefix(&self.root) else { return 0 };
        if rel.as_os_str().is_empty() {
            return FILES;
        }
        if rel.file_name().is_some_and(|n| n == ".gitignore") && rel.parent().is_some_and(|p| p.as_os_str().is_empty()) {
            self.ignore = repo_ignore(&self.root);
            return FILES;
        }
        // Not stat'ing each path: a path's ignored parent folders are matched as folders anyway.
        let ignored = |g: &Gitignore| g.matched_path_or_any_parents(rel, false).is_ignore();
        if ignored(&self.ignore) || ignored(&self.global) { 0 } else { FILES }
    }
}

/// The repository's .gitignore and .git/info/exclude. Nested .gitignore files are not read: a path
/// only they leave out costs a refresh, never a missed change.
fn repo_ignore(root: &Path) -> Gitignore {
    let mut b = GitignoreBuilder::new(root);
    b.add(root.join(".gitignore"));
    b.add(root.join(".git/info/exclude"));
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

/// Files in .git whose change can change what the Git panel shows. Objects, logs and lock files
/// change along with these, so they are left out.
fn is_git_state(rel: &Path) -> bool {
    let s = rel.to_string_lossy();
    matches!(s.as_ref(), "index" | "HEAD" | "packed-refs" | "MERGE_HEAD" | "REBASE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD")
        || (s.starts_with("refs/") && !s.ends_with(".lock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_changes_into_kinds() {
        let dir = std::env::temp_dir().join(format!("tern-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git/info")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::write(dir.join(".git/info/exclude"), "secret.txt\n").unwrap();
        let mut f = Filter::new(dir.clone());
        f.global = Gitignore::empty();
        assert_eq!(f.classify(&dir.join("src/main.rs")), FILES);
        assert_eq!(f.classify(&dir.join("target/debug/tern")), 0, "ignored folders are dropped");
        assert_eq!(f.classify(&dir.join("server.log")), 0);
        assert_eq!(f.classify(&dir.join("secret.txt")), 0, ".git/info/exclude counts too");
        assert_eq!(f.classify(&dir.join(".git/index")), GIT);
        assert_eq!(f.classify(&dir.join(".git/refs/heads/main")), GIT);
        assert_eq!(f.classify(&dir.join(".git/objects/ab/cdef")), 0);
        assert_eq!(f.classify(&dir.join(".git/index.lock")), 0);
        assert_eq!(f.classify(Path::new("/elsewhere/file")), 0);
        // Changing .gitignore takes effect at once.
        std::fs::write(dir.join(".gitignore"), "").unwrap();
        assert_eq!(f.classify(&dir.join(".gitignore")), FILES);
        assert_eq!(f.classify(&dir.join("server.log")), FILES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
