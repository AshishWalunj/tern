//! Path helpers: shortening paths for display, resolving what you typed, finding file paths in
//! terminal output.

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

#[derive(Debug, Clone, PartialEq)]
pub struct PathMatch {
    /// The text as it appears, including any `:line:col`.
    pub text: String,
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// Character offset of `text` in the line.
    pub start: usize,
}

fn is_token_char(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '\'' | '"' | '`' | '<' | '>' | '|' | ';')
}

/// Find tokens in a terminal line that may be file paths (`src/app.ts:12:5`, `./x.rs(3,4)`,
/// `~/notes.md`). The caller checks which exist.
pub fn find_path_candidates(line: &str) -> Vec<PathMatch> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_token_char(chars[i]) {
            i += 1;
            continue;
        }
        let begin = i;
        while i < chars.len() && is_token_char(chars[i]) {
            i += 1;
        }
        let mut start = begin;
        let mut token: String = chars[begin..i].iter().collect();
        if token.contains("://") {
            continue;
        }
        while token.starts_with(['(', '[', '{']) {
            token.remove(0);
            start += 1;
        }
        let paren_pos = |t: &str| {
            t.ends_with(')')
                && t.rfind('(').is_some_and(|o| t[o + 1..t.len() - 1].split(',').all(|n| !n.trim().is_empty() && n.trim().chars().all(|c| c.is_ascii_digit())))
        };
        while token.ends_with([',', '.', ':', ';', ')', ']', '}']) && !paren_pos(&token) {
            token.pop();
        }
        if token.is_empty() {
            continue;
        }
        let (path, line_no, col) = split_position(&token);
        let has_slash = path.contains('/');
        let has_ext = path.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && !stem.ends_with('/')
                && ext.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
        if !has_slash && !has_ext {
            continue;
        }
        if path.len() < 2 || path.chars().all(|c| matches!(c, '.' | '/' | '~')) {
            continue;
        }
        out.push(PathMatch { text: token.clone(), path, line: line_no, column: col, start });
    }
    out
}

/// Split `file:12:5`, `file:12` or `file(12,5)` into the path and position.
fn split_position(token: &str) -> (String, Option<u32>, Option<u32>) {
    if let Some(open) = token.rfind('(')
        && token.ends_with(')')
    {
        let inner = &token[open + 1..token.len() - 1];
        let nums: Vec<&str> = inner.split(',').map(str::trim).collect();
        if nums.len() == 2 && nums.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            return (token[..open].to_string(), nums[0].parse().ok(), nums[1].parse().ok());
        }
    }
    let t = token.trim_end_matches(':');
    let parts: Vec<&str> = t.rsplitn(3, ':').collect();
    let num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    match parts.as_slice() {
        [col, line, path] if num(col) && num(line) => (path.to_string(), line.parse().ok(), col.parse().ok()),
        [line, rest @ ..] if num(line) && !rest.is_empty() => {
            let path = t[..t.len() - line.len() - 1].to_string();
            (path, line.parse().ok(), None)
        }
        _ => (t.to_string(), None, None),
    }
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

    #[test]
    fn finds_paths_with_positions() {
        let found = find_path_candidates("error in src/app.ts:12:5 and ./lib/util.js(3,4) see README.md.");
        let got: Vec<_> = found.iter().map(|f| (f.path.as_str(), f.line, f.column)).collect();
        assert_eq!(got, vec![("src/app.ts", Some(12), Some(5)), ("./lib/util.js", Some(3), Some(4)), ("README.md", None, None)]);
    }

    #[test]
    fn finds_absolute_and_home_paths() {
        let found = find_path_candidates("open /etc/hosts or ~/notes/todo.md");
        let got: Vec<_> = found.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(got, vec!["/etc/hosts", "~/notes/todo.md"]);
    }

    #[test]
    fn skips_words_versions_and_urls() {
        assert!(find_path_candidates("hello world v1.2.3 1.2.3 https://example.com/a/b.html done").is_empty());
    }

    #[test]
    fn reports_start_offsets() {
        let line = "M  src/x.ts";
        let f = &find_path_candidates(line)[0];
        let s: String = line.chars().skip(f.start).take(f.text.chars().count()).collect();
        assert_eq!(s, "src/x.ts");
    }
}
