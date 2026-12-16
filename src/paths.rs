//! Path helpers: shortening paths for display, resolving what you typed.

use std::path::{Component, Path, PathBuf};

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Replace the home folder prefix with `~`.
pub fn tildify(p: &Path, home: &Path) -> String {
    if p == home {
        return "~".into();
    }
    match p.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => p.display().to_string(),
    }
}

/// Shorten every folder except the last `keep` to its first letter: `~/D/C/terminal/src`.
pub fn abbreviate(p: &Path, home: &Path, keep: usize) -> String {
    let t = tildify(p, home);
    let parts: Vec<&str> = t.split('/').collect();
    if parts.len() <= keep + 1 {
        return t;
    }
    let cut = parts.len() - keep;
    let mut out: Vec<String> = parts[..cut]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if i == 0 && (*s == "~" || s.is_empty()) {
                (*s).to_string()
            } else if let Some(rest) = s.strip_prefix('.') {
                format!(".{}", rest.chars().next().map(String::from).unwrap_or_default())
            } else {
                s.chars().next().map(String::from).unwrap_or_default()
            }
        })
        .collect();
    out.extend(parts[cut..].iter().map(|s| (*s).to_string()));
    out.join("/")
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// `path` as seen from the one of `folders` it is in (the innermost, if one holds another). None when
/// it is in none of them.
pub fn relative<'a>(path: &'a Path, folders: &[PathBuf]) -> Option<&'a Path> {
    folders.iter().filter_map(|f| path.strip_prefix(f).ok()).min_by_key(|rest| rest.components().count())
}

/// Resolve `target` against `base`, handling `~`, `.` and `..`, without touching the disk.
pub fn resolve(base: &Path, target: &str, home: &Path) -> PathBuf {
    let joined = if target == "~" {
        home.to_path_buf()
    } else if let Some(rest) = target.strip_prefix("~/") {
        home.join(rest)
    } else if target.starts_with('/') {
        PathBuf::from(target)
    } else {
        base.join(target)
    };
    let mut out = PathBuf::from("/");
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s),
            _ => {}
        }
    }
    out
}

/// The file or folder a `file://` URL names; None for any other URL.
pub fn from_url(url: &str) -> Option<PathBuf> {
    let path = url::Url::parse(url).ok().filter(|u| u.scheme() == "file")?.to_file_path().ok()?;
    // A folder's URL ends with a slash, which would be saved with the project's folder.
    Some(path.components().collect())
}

/// The folder to open for a file with no workspace open: the git repository it is in, else its own folder.
pub fn project_of(file: &Path) -> Option<&Path> {
    let folder = file.parent()?;
    Some(folder.ancestors().find(|d| d.join(".git").exists()).unwrap_or(folder))
}

/// Paths as a shell (or Claude Code) reads them when they are dropped on a terminal: each one with a
/// backslash before characters the shell would treat specially, as Terminal.app does, separated by spaces
/// and followed by a space.
pub fn drop_text(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for p in paths {
        for ch in p.to_string_lossy().chars() {
            if !(ch.is_alphanumeric() || "/._-+,@%:=".contains(ch)) {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_paths_are_escaped_for_the_shell() {
        let paths = [PathBuf::from("/Users/me/Screen Shot (2).png"), PathBuf::from("/tmp/it's&$x;~/café.rs")];
        assert_eq!(drop_text(&paths), "/Users/me/Screen\\ Shot\\ \\(2\\).png /tmp/it\\'s\\&\\$x\\;\\~/café.rs ");
        assert_eq!(drop_text(&[PathBuf::from("/a/b-c_d.e")]), "/a/b-c_d.e ");
    }

    #[test]
    fn file_urls_become_paths() {
        let path = |url| from_url(url).map(|p| p.display().to_string());
        assert_eq!(path("file:///Users/me/notes.md").as_deref(), Some("/Users/me/notes.md"));
        assert_eq!(path("file:///tmp/caf%C3%A9%20%E6%97%A5%E6%9C%AC%20100%25%20%231.txt").as_deref(), Some("/tmp/café 日本 100% #1.txt"));
        assert_eq!(path("file://localhost/etc/hosts").as_deref(), Some("/etc/hosts"));
        assert_eq!(path("file:///Users/me/code/").as_deref(), Some("/Users/me/code"), "a folder's slash is not kept");
        assert_eq!(path("file:///").as_deref(), Some("/"));
        for other in ["https://example.com/a.md", "tern://open", "/Users/me/notes.md", "file://server/share/a.md", ""] {
            assert_eq!(path(other), None, "{other}");
        }
    }

    #[test]
    fn a_files_project_is_its_repository_or_its_folder() {
        let dir = std::env::temp_dir().join(format!("tern-paths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("repo/.git")).unwrap();
        std::fs::create_dir_all(dir.join("repo/src/deep")).unwrap();
        assert_eq!(project_of(&dir.join("repo/src/deep/a.rs")), Some(dir.join("repo").as_path()));
        assert_eq!(project_of(&dir.join("repo/a.rs")), Some(dir.join("repo").as_path()));
        assert_eq!(project_of(&dir.join("notes.txt")), Some(dir.as_path()));
        assert_eq!(project_of(Path::new("/")), None);
        std::fs::remove_dir_all(dir).ok();
    }

    fn home() -> PathBuf {
        PathBuf::from("/Users/me")
    }

    #[test]
    fn tildify_and_abbreviate() {
        let h = home();
        assert_eq!(tildify(Path::new("/Users/me"), &h), "~");
        assert_eq!(tildify(Path::new("/Users/me/code"), &h), "~/code");
        assert_eq!(tildify(Path::new("/Users/meow"), &h), "/Users/meow");
        assert_eq!(abbreviate(Path::new("/Users/me/Developer/Contribute/terminal/src"), &h, 2), "~/D/C/terminal/src");
        assert_eq!(abbreviate(Path::new("/Users/me/code"), &h, 2), "~/code");
        assert_eq!(abbreviate(Path::new("/Users/me/.config/nvim/lua"), &h, 2), "~/.c/nvim/lua");
        assert_eq!(abbreviate(Path::new("/usr/local/lib/node"), &h, 2), "/u/l/lib/node");
    }

    #[test]
    fn relative_to_the_innermost_folder() {
        let folders = [PathBuf::from("/code/shop"), PathBuf::from("/code/shop/web"), PathBuf::from("/code/blog")];
        assert_eq!(relative(Path::new("/code/shop/api/main.rs"), &folders), Some(Path::new("api/main.rs")));
        assert_eq!(relative(Path::new("/code/shop/web/src/app.ts"), &folders), Some(Path::new("src/app.ts")));
        assert_eq!(relative(Path::new("/code/shop/website.md"), &folders), Some(Path::new("website.md")), "a longer name is not inside");
        assert_eq!(relative(Path::new("/code/notes.md"), &folders), None);
        assert_eq!(relative(Path::new("/code/shop/api/main.rs"), &[]), None);
    }

    #[test]
    fn resolve_paths() {
        let h = home();
        let b = Path::new("/a/b");
        assert_eq!(resolve(b, "c.txt", &h), PathBuf::from("/a/b/c.txt"));
        assert_eq!(resolve(b, "./c.txt", &h), PathBuf::from("/a/b/c.txt"));
        assert_eq!(resolve(b, "../c.txt", &h), PathBuf::from("/a/c.txt"));
        assert_eq!(resolve(b, "/x/y", &h), PathBuf::from("/x/y"));
        assert_eq!(resolve(b, "~/x", &h), PathBuf::from("/Users/me/x"));
    }
}
