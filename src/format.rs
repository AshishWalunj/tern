//! Format Document: runs the formatter a file's type uses (rustfmt, prettier, ruff, gofmt, …) on the
//! editor's text and returns the result. Tern bundles no formatter: it uses the project's own (such as
//! `node_modules/.bin/prettier`) or one on the PATH your login shell sets, since an app opened from the
//! Dock starts with only the system's folders on its PATH.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Longest a formatter may run before it is stopped.
const TIMEOUT: Duration = Duration::from_secs(20);

/// A formatter Tern knows: the program, its arguments (`{path}` stands for the file's path) and how to
/// install it, for the message when it is missing.
#[derive(Debug, PartialEq)]
pub struct Tool {
    pub name: &'static str,
    pub args: Vec<String>,
    pub install: &'static str,
}

/// The file types Format Document handles, for the message about one it doesn't.
pub const SUPPORTED: &str = "Rust, JavaScript, TypeScript, JSON, CSS, HTML, Markdown, YAML, Python, Go, shell, TOML, C and C++ files";

/// The formatters for a file, best first, or none for a type Tern doesn't format.
pub fn tools_for(path: &Path) -> Vec<Tool> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let p = path.to_string_lossy().to_string();
    let tool = |name, args: &[&str], install| Tool { name, args: args.iter().map(|a| a.replace("{path}", &p)).collect(), install };
    match ext.as_str() {
        "rs" => {
            let edition = rust_edition(path);
            let args: Vec<&str> = match &edition {
                Some(e) => vec!["--edition", e.as_str()],
                None => vec![],
            };
            vec![tool("rustfmt", &args, "rustup component add rustfmt")]
        }
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "json" | "jsonc" | "json5" | "css" | "scss" | "less" | "html" | "htm" | "vue"
        | "svelte" | "md" | "mdx" | "markdown" | "yaml" | "yml" | "graphql" | "gql" => {
            vec![tool("prettier", &["--stdin-filepath", "{path}"], "npm install --save-dev prettier (in the project)")]
        }
        "py" | "pyi" => vec![
            tool("ruff", &["format", "--stdin-filename", "{path}", "-"], "pip install ruff, or brew install ruff"),
            tool("black", &["--quiet", "--stdin-filename", "{path}", "-"], "pip install black"),
        ],
        "go" => vec![tool("gofmt", &[], "brew install go")],
        "sh" | "bash" | "zsh" => vec![tool("shfmt", &["--filename", "{path}"], "brew install shfmt")],
        "toml" => vec![tool("taplo", &["fmt", "-"], "brew install taplo")],
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "m" | "mm" => {
            vec![tool("clang-format", &["--assume-filename={path}"], "brew install clang-format")]
        }
        _ => vec![],
    }
}

/// The Rust edition of the crate a file belongs to, from the nearest Cargo.toml: rustfmt reading from
/// stdin would otherwise parse it as 2015 Rust.
fn rust_edition(path: &Path) -> Option<String> {
    for dir in path.ancestors().skip(1) {
        let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) else { continue };
        let set = text.lines().map(str::trim).find_map(|l| l.strip_prefix("edition")?.trim_start().strip_prefix('=')?.split('"').nth(1).map(String::from));
        if set.is_some() {
            return set;
        }
        // `edition.workspace = true` leaves it to the workspace's Cargo.toml further up.
        if text.contains("[package]") && !text.contains("edition") {
            return Some("2015".into());
        }
    }
    None
}

/// The folders to look for a formatter in: the project's `node_modules/.bin` folders nearest the file
/// first, then the PATH of your login shell, then the usual install folders.
fn search_dirs(file: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = file.ancestors().skip(1).map(|d| d.join("node_modules/.bin")).collect();
    dirs.extend(user_path().iter().cloned());
    dirs
}

/// Your login shell's PATH, read once (it takes a moment), with the usual install folders added.
fn user_path() -> &'static Vec<PathBuf> {
    static PATH: OnceLock<Vec<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let mut dirs: Vec<PathBuf> = vec![];
        let shell = std::env::var("SHELL").ok().filter(|s| Path::new(s).exists()).unwrap_or_else(|| "/bin/zsh".into());
        let marker = "__TERN_PATH__";
        // The marker skips anything the shell's startup files print first.
        let out = run_with_timeout(Command::new(shell).args(["-l", "-c", &format!("printf '{marker}%s' \"$PATH\"")]), b"", Duration::from_secs(3))
            .ok()
            .and_then(|(ok, out, _)| ok.then_some(out))
            .unwrap_or_default();
        if let Some((_, path)) = out.rsplit_once(marker) {
            dirs.extend(std::env::split_paths(path.trim()));
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        let home = crate::paths::home();
        for d in [".cargo/bin", ".local/bin", "go/bin", ".bun/bin", ".deno/bin"] {
            dirs.push(home.join(d));
        }
        dirs.extend(["/opt/homebrew/bin", "/opt/homebrew/opt/rustup/bin", "/usr/local/bin", "/usr/local/go/bin"].map(PathBuf::from));
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| seen.insert(d.clone()));
        dirs
    })
}

fn find_program(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    dirs.iter().map(|d| d.join(name)).find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Runs a program with `input` on its stdin: whether it succeeded, its stdout and its stderr. Stopped
/// after `timeout`.
pub fn run_with_timeout(cmd: &mut Command, input: &[u8], timeout: Duration) -> Result<(bool, String, String), String> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    // Written and read on threads, so a large file can't fill a pipe and stall both sides.
    let mut stdin = child.stdin.take();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(&input);
        }
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("it took longer than {} seconds", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = writer.join();
    Ok((status.success(), out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// Formats `text`, the contents of `file`: the formatted text and the formatter's name, or a message
/// that says why not.
pub fn format(file: &Path, text: &str) -> Result<(String, &'static str), String> {
    let name = crate::paths::file_name(file);
    let tools = tools_for(file);
    if tools.is_empty() {
        return Err(format!("Tern can't format {name}: Format Document works on {SUPPORTED}."));
    }
    let dirs = search_dirs(file);
    let Some((tool, program)) = tools.iter().find_map(|t| find_program(t.name, &dirs).map(|p| (t, p))) else {
        let t = &tools[0];
        return Err(format!("{name} is formatted with {}, which isn't installed. Install it with: {}", t.name, t.install));
    };
    let path = std::env::join_paths(user_path()).unwrap_or_default();
    let dir = file.parent().filter(|d| d.is_dir()).map(Path::to_path_buf).unwrap_or_else(crate::paths::home);
    let mut cmd = Command::new(&program);
    cmd.args(&tool.args).current_dir(dir).env("PATH", path);
    let (ok, out, err) = run_with_timeout(&mut cmd, text.as_bytes(), TIMEOUT).map_err(|e| format!("{} couldn't format {name}: {e}", tool.name))?;
    if !ok || (out.is_empty() && !text.is_empty()) {
        let reason: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).take(4).collect();
        let reason = if reason.is_empty() { "it stopped with an error".to_string() } else { reason.join("\n") };
        return Err(format!("{} couldn't format {name}:\n{reason}", tool.name));
    }
    Ok((out, tool.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_formatter_by_file_type() {
        let names = |p: &str| tools_for(Path::new(p)).iter().map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(names("/a/b.tsx"), ["prettier"]);
        assert_eq!(names("/a/README.MD"), ["prettier"], "the extension's case doesn't matter");
        assert_eq!(names("/a/x.py"), ["ruff", "black"], "ruff first, black if it is missing");
        assert_eq!(names("/a/x.go"), ["gofmt"]);
        assert_eq!(names("/a/x.toml"), ["taplo"]);
        assert!(names("/a/x.xyz").is_empty() && names("/a/Makefile").is_empty());
        assert_eq!(tools_for(Path::new("/a/b.ts"))[0].args, ["--stdin-filepath", "/a/b.ts"], "prettier finds the project's settings from the path");
    }

    #[test]
    fn rustfmt_gets_the_crates_edition() {
        let dir = std::env::temp_dir().join(format!("tern-format-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\nedition = \"2024\"\n").unwrap();
        assert_eq!(tools_for(&dir.join("src/main.rs"))[0].args, ["--edition", "2024"]);
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(tools_for(&dir.join("src/main.rs"))[0].args, ["--edition", "2015"], "Cargo's default");
        // A crate in a workspace that sets the edition for all of them.
        std::fs::create_dir_all(dir.join("crates/a/src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[workspace]\n[workspace.package]\nedition = \"2021\"\n").unwrap();
        std::fs::write(dir.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\nedition.workspace = true\n").unwrap();
        assert_eq!(tools_for(&dir.join("crates/a/src/lib.rs"))[0].args, ["--edition", "2021"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_a_type_it_cant_format() {
        let err = format(Path::new("/tmp/notes.xyz"), "x").unwrap_err();
        assert!(err.starts_with("Tern can't format notes.xyz: Format Document works on Rust"), "{err}");
    }
}
