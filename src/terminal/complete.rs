//! Suggestions while typing at the shell prompt: the entries of the folder named by the word being
//! typed that start with what was typed so far. After `cd` and the like, only folders are listed.
//!
//! The command line is read from the screen, from where typing started to the cursor, so it stays
//! right after history recall, Ctrl+W and the shell's own completion.

use std::path::Path;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

/// Commands whose argument is a folder: only folders are suggested for them.
const FOLDER_COMMANDS: &[&str] = &["cd", "pushd", "rmdir"];

/// How many entries of one folder are read. Bigger folders are rare at a prompt.
const MAX_READ: usize = 20_000;

/// How many matches are kept for the list.
const MAX_MATCHES: usize = 200;

/// The word being typed at the end of the command line, when it can name a path.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// The command it is an argument of (`cd`), empty when the word is the command itself.
    pub command: String,
    /// The folder part, unescaped, with its trailing slash: `src/`, `~/`, `/`, or empty.
    pub dir: String,
    /// The part after the last slash, unescaped: what entry names must start with.
    pub prefix: String,
    /// The prefix as it appears on screen (with its backslashes and quotes), to erase or extend it.
    pub typed: String,
}

impl Word {
    pub fn folders_only(&self) -> bool {
        FOLDER_COMMANDS.contains(&self.command.as_str())
    }

    /// Worth listing: something was typed, or the command takes a folder (`cd ` lists them all).
    fn worth_listing(&self) -> bool {
        !self.dir.is_empty() || !self.prefix.is_empty() || self.folders_only()
    }

    /// The entry of `items` (what `matching` gave for this word) that is highlighted before the
    /// user picks one, and that Enter then types instead of running the command. Only where that
    /// can't change a command that was right as typed: the word must name a folder that is there
    /// (after `cd`) and names none yet. After other commands it may not be a path at all
    /// (`cargo test` beside a `tests` folder) or be a new name (`mv a notes` beside `notes.txt`).
    pub fn first_choice(&self, items: &[Entry]) -> Option<usize> {
        if !self.folders_only() || items.is_empty() || matches!(self.prefix.as_str(), "" | "." | "..") {
            return None;
        }
        // Any case: that is the same folder on a Mac's disk, and `matching` lists it for that reason.
        let lower = self.prefix.to_lowercase();
        let typed_in_full = items.iter().any(|e| e.name.to_lowercase() == lower);
        (!typed_in_full).then_some(0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

/// Splits `line` (the command line up to the cursor) the way a shell does, closely enough to find the
/// last word and the command it belongs to. None when the word cannot be a path to complete: a
/// flag, a variable or glob, an open quote, or a command name (unless it has a slash, like `./run`).
pub fn parse(line: &str) -> Option<Word> {
    let mut lx = Lexer::default();
    for ch in line.chars() {
        if lx.escaped {
            lx.escaped = false;
        } else if let Some(q) = lx.quote {
            lx.raw.push(ch);
            if ch == q {
                lx.quote = None;
            } else if q == '"' && ch == '\\' {
                lx.escaped = true;
            } else {
                lx.push_value(ch);
            }
            continue;
        } else {
            match ch {
                '\\' => {
                    lx.raw.push(ch);
                    lx.escaped = true;
                    lx.in_word = true;
                    continue;
                }
                '\'' | '"' => {
                    lx.raw.push(ch);
                    lx.quote = Some(ch);
                    lx.in_word = true;
                    continue;
                }
                c if c.is_whitespace() => {
                    lx.end_word();
                    continue;
                }
                ';' | '|' | '&' | '(' | ')' => {
                    // A new command starts after these.
                    lx.end_word();
                    lx.command = None;
                    lx.index = 0;
                    continue;
                }
                '<' | '>' => {
                    lx.end_word();
                    lx.index = lx.index.max(1); // what follows is a file, even right after `>`
                    continue;
                }
                _ => {}
            }
        }
        lx.raw.push(ch);
        lx.in_word = true;
        lx.push_value(ch);
    }

    if lx.escaped || lx.quote.is_some() {
        return None; // the word is unfinished in a way that is not worth guessing
    }
    let value = lx.value;
    if lx.index == 0 && !value.contains('/') {
        return None; // a command name, not a path
    }
    if value.starts_with('-') || value.contains(['$', '`', '*', '?', '{']) || (value.starts_with('~') && !value.starts_with("~/")) {
        return None;
    }
    let (dir, prefix) = match value.rfind('/') {
        Some(i) => (value[..=i].to_string(), value[i + 1..].to_string()),
        None => (String::new(), value),
    };
    let typed: String = lx.raw.chars().skip(lx.raw_before_prefix).collect();
    Some(Word { command: lx.command.unwrap_or_default(), dir, prefix, typed })
}

/// The state of `parse` as it walks the line.
#[derive(Default)]
struct Lexer {
    /// The first word of the current command.
    command: Option<String>,
    /// Words before the current one, in this command.
    index: usize,
    /// The current word as typed, and as the shell reads it.
    raw: String,
    value: String,
    /// Characters of `raw` up to and including its last slash.
    raw_before_prefix: usize,
    in_word: bool,
    quote: Option<char>,
    escaped: bool,
}

impl Lexer {
    fn push_value(&mut self, ch: char) {
        self.value.push(ch);
        if ch == '/' {
            self.raw_before_prefix = self.raw.chars().count();
        }
    }

    fn end_word(&mut self) {
        if self.in_word {
            if self.index == 0 {
                self.command = Some(std::mem::take(&mut self.value));
            }
            self.index += 1;
        }
        self.raw.clear();
        self.value.clear();
        self.in_word = false;
        self.raw_before_prefix = 0;
    }
}

/// A folder's entries; links to folders count as folders. None when it cannot be read.
pub fn read_folder(dir: &Path) -> Option<Vec<Entry>> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).ok()?.flatten().take(MAX_READ) {
        let name = e.file_name().to_string_lossy().into_owned();
        let dir = match e.file_type() {
            Ok(t) if t.is_symlink() => e.path().is_dir(),
            Ok(t) => t.is_dir(),
            Err(_) => false,
        };
        out.push(Entry { name, dir });
    }
    Some(out)
}

/// The entries that start with the word's prefix: exact-case matches first, then folders, then by
/// name. Hidden entries only when the prefix starts with a dot. Empty when the only match is the
/// file already typed in full, since there is nothing left to suggest.
pub fn matching(entries: &[Entry], word: &Word) -> Vec<Entry> {
    if !word.worth_listing() {
        return vec![];
    }
    let prefix = word.prefix.as_str();
    let lower = prefix.to_lowercase();
    let folders_only = word.folders_only();
    let mut hits: Vec<(bool, &Entry)> = entries
        .iter()
        .filter(|e| (!folders_only || e.dir) && (prefix.starts_with('.') || !e.name.starts_with('.')))
        .filter_map(|e| {
            if e.name.starts_with(prefix) {
                Some((true, e))
            } else if e.name.to_lowercase().starts_with(&lower) {
                Some((false, e))
            } else {
                None
            }
        })
        .collect();
    if let [(_, only)] = hits.as_slice()
        && !only.dir
        && only.name == prefix
    {
        return vec![];
    }
    hits.sort_by_cached_key(|(exact, e)| (!exact, !e.dir, e.name.to_lowercase()));
    hits.into_iter().take(MAX_MATCHES).map(|(_, e)| e.clone()).collect()
}

/// A name as the shell must read it: spaces and special characters behind a backslash.
pub fn escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (i, ch) in name.chars().enumerate() {
        let special = matches!(
            ch,
            ' ' | '\t' | '\'' | '"' | '\\' | '(' | ')' | '[' | ']' | '{' | '}' | '&' | ';' | '|' | '<' | '>' | '$' | '`' | '*' | '?' | '!' | '#' | '^'
        );
        if special || (i == 0 && matches!(ch, '~' | '=')) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The keys that turn the typed prefix into `entry`: what is missing when the name starts with what
/// was typed, otherwise backspaces and the whole name. Folders end in a slash (so their contents
/// are suggested next), files in a space.
pub fn completion(word: &Word, entry: &Entry) -> Vec<u8> {
    let mut name = escape(&entry.name);
    name.push(if entry.dir { '/' } else { ' ' });
    if let Some(rest) = name.strip_prefix(word.typed.as_str()) {
        return rest.as_bytes().to_vec();
    }
    let mut out = vec![0x7f; word.typed.chars().count()];
    out.extend(name.bytes());
    out
}

/// The text from `start` (an absolute row, counted from the top of the scrollback, and a column)
/// to the cursor. None when the cursor is before `start`, or a line break (not a wrapped line)
/// lies between them: then `start` no longer marks where this command line begins.
pub fn typed_line<T>(term: &Term<T>, start: (i32, usize)) -> Option<String> {
    let grid = term.grid();
    let history = grid.history_size() as i32;
    let cursor = grid.cursor.point;
    let first = start.0 - history;
    if first < -history || (cursor.line.0, cursor.column.0) < (first, start.1) {
        return None;
    }
    let cols = term.columns();
    let mut text = String::new();
    for line in first..=cursor.line.0 {
        let row = &grid[Line(line)];
        if line < cursor.line.0 && !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
            return None;
        }
        let from = if line == first { start.1 } else { 0 };
        let to = if line == cursor.line.0 { cursor.column.0 } else { cols };
        for col in from..to.min(cols) {
            let cell = &row[Column(col)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
        }
    }
    Some(text)
}

/// Where the cursor is, as `typed_line` counts it.
pub fn cursor_mark<T>(term: &Term<T>) -> (i32, usize) {
    let grid = term.grid();
    let p = grid.cursor.point;
    (p.line.0 + grid.history_size() as i32, p.column.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(line: &str) -> Option<(String, String, String, String)> {
        parse(line).map(|w| (w.command, w.dir, w.prefix, w.typed))
    }

    fn w(command: &str, dir: &str, prefix: &str, typed: &str) -> Option<(String, String, String, String)> {
        Some((command.into(), dir.into(), prefix.into(), typed.into()))
    }

    #[test]
    fn finds_the_word_being_typed() {
        assert_eq!(word("cd sr"), w("cd", "", "sr", "sr"));
        assert_eq!(word("cd "), w("cd", "", "", ""));
        assert_eq!(word("cd src/te"), w("cd", "src/", "te", "te"));
        assert_eq!(word("cat ~/Doc"), w("cat", "~/", "Doc", "Doc"));
        assert_eq!(word("ls /usr/lo"), w("ls", "/usr/", "lo", "lo"));
        assert_eq!(word("vim a.txt b"), w("vim", "", "b", "b"));
        assert_eq!(word("  cd   x"), w("cd", "", "x", "x"));
    }

    #[test]
    fn reads_escapes_and_quotes() {
        assert_eq!(word("cd My\\ Fo"), w("cd", "", "My Fo", "My\\ Fo"));
        assert_eq!(word("cd 'My Folder'/sr"), w("cd", "My Folder/", "sr", "sr"));
        assert_eq!(word("cd \"a b\"c"), w("cd", "", "a bc", "\"a b\"c"));
        assert_eq!(word("cd \"My Fo"), None, "open quote");
        assert_eq!(word("cd My\\"), None, "dangling backslash");
    }

    #[test]
    fn follows_the_command_after_separators() {
        assert_eq!(word("make && cd sr"), w("cd", "", "sr", "sr"));
        assert_eq!(word("ls | grep x; cd ."), w("cd", "", ".", "."));
        assert_eq!(word("echo hi >ou"), w("echo", "", "ou", "ou"));
        assert_eq!(word("(cd sr"), w("cd", "", "sr", "sr"));
    }

    #[test]
    fn skips_words_that_are_not_paths() {
        assert_eq!(word("c"), None, "command name");
        assert_eq!(word(""), None);
        assert_eq!(word("ls -l"), None, "flag");
        assert_eq!(word("echo $HO"), None, "variable");
        assert_eq!(word("ls *.r"), None, "glob");
        assert_eq!(word("cd ~us"), None, "another user's home");
        assert_eq!(word("./scr"), w("", "./", "scr", "scr"), "a command with a slash is a path");
    }

    fn entries() -> Vec<Entry> {
        let e = |name: &str, dir: bool| Entry { name: name.into(), dir };
        vec![e("src", true), e("Scripts", true), e("server.rs", false), e("README.md", false), e(".git", true), e("docs", true), e("setup.sh", false)]
    }

    fn names(line: &str) -> Vec<String> {
        matching(&entries(), &parse(line).unwrap()).into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn cd_lists_only_folders() {
        assert_eq!(names("cd s"), ["src", "Scripts"]);
        assert_eq!(names("cd "), ["docs", "Scripts", "src"]);
        assert_eq!(names("cd ."), [".git"], "hidden folders once a dot is typed");
    }

    #[test]
    fn other_commands_list_files_too() {
        assert_eq!(names("cat s"), ["src", "server.rs", "setup.sh", "Scripts"], "exact case first, then folders");
        assert_eq!(names("cat "), Vec::<String>::new(), "nothing typed yet");
        assert_eq!(names("cat README.md"), Vec::<String>::new(), "already typed in full");
        assert_eq!(names("cat r"), ["README.md"], "any case");
    }

    fn first(line: &str) -> Option<String> {
        let word = parse(line).unwrap();
        let items = matching(&entries(), &word);
        word.first_choice(&items).map(|i| items[i].name.clone())
    }

    #[test]
    fn highlights_a_folder_only_where_enter_can_take_it() {
        assert_eq!(first("cd s"), Some("src".into()), "after cd, what is typed has to become a folder");
        assert_eq!(first("cd sc"), Some("Scripts".into()), "any case");
        assert_eq!(first("cd src"), None, "typed in full: Enter runs it");
        assert_eq!(first("cd scripts"), None, "in full, in another case");
        assert_eq!(first("cd "), None, "nothing typed: Enter runs cd alone");
        assert_eq!(first("cd ."), None, "the folder you are in");
        assert_eq!(first("cd .g"), Some(".git".into()));
        assert_eq!(first("cat s"), None, "after other commands the word may not be a path");
        assert_eq!(first("cat src/s"), None);
        assert_eq!(parse("cd x").unwrap().first_choice(&[]), None);
    }

    #[test]
    fn completion_keys() {
        let dir = Entry { name: "My Folder".into(), dir: true };
        let file = Entry { name: "server.rs".into(), dir: false };
        assert_eq!(completion(&parse("cd My").unwrap(), &dir), b"\\ Folder/".to_vec());
        assert_eq!(completion(&parse("cd My\\ F").unwrap(), &dir), b"older/".to_vec());
        assert_eq!(completion(&parse("cat se").unwrap(), &file), b"rver.rs ".to_vec());
        // Different case: erase what was typed and type the name.
        assert_eq!(completion(&parse("cat SE").unwrap(), &file), [&[0x7f, 0x7f][..], b"server.rs "].concat());
    }

    #[test]
    fn escapes_special_characters() {
        assert_eq!(escape("a b(1)&c"), "a\\ b\\(1\\)\\&c");
        assert_eq!(escape("~x=y"), "\\~x=y");
        assert_eq!(escape("plain-name.txt"), "plain-name.txt");
    }
}
