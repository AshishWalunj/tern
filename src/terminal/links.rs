//! Finds the link at a place in a program's output: a web address, a Markdown link, or a path to a file or
//! folder, with its line and column. `link_at` needs only the text and a way to ask which paths exist, so
//! anything that shows an agent's output can use it; `LogicalLine` reads that text from a terminal.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;

use crate::paths;

/// How many cells of a wrapped line are read on each side of the pointer: more than any address in use.
const REACH: usize = 8192;
/// The most words a path with spaces may have when it is neither quoted nor escaped.
const WORDS: usize = 6;
/// How many brackets or lists around the pointer are tried as the edges of a path.
const DEPTH: usize = 5;

/// A web or mail address. The text comes from whatever a program printed, so `parse` is the only way to
/// make one, and it takes only the schemes that are safe to hand to another app.
#[derive(Debug, Clone, PartialEq)]
pub struct Url(String);

impl Url {
    pub fn parse(text: &str) -> Option<Url> {
        let (scheme, rest) = text.split_once(':')?;
        let rest = match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => rest.strip_prefix("//")?,
            "mailto" => rest,
            _ => return None,
        };
        let named = rest.starts_with(|c: char| c.is_alphanumeric() || c == '[');
        (named && !text.contains(|c: char| c.is_whitespace() || c.is_control())).then(|| Url(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A page for a browser, rather than an address to write to.
    pub fn is_web(&self) -> bool {
        self.0.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("http"))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Url(Url),
    /// A file or folder that is there.
    Path {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    /// Clearly written as a path (it has a slash, or a name and a line number), but nothing is there.
    Missing(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub target: Target,
    /// The characters it covers.
    pub range: Range<usize>,
}

/// Where a path as written leads, if a file or folder is there.
pub type Find<'a> = &'a dyn Fn(&str) -> Option<PathBuf>;

/// The link at character `at` of a line of output. `find` is asked only about text around `at` that looks
/// like a path.
pub fn link_at(text: &[char], at: usize, find: Find) -> Option<Link> {
    if at >= text.len() {
        return None;
    }
    let mut missing = None;
    // A path that isn't there is the answer only when nothing else is.
    let mut found = |link: Option<Link>| {
        let link = link.filter(|l| l.range.contains(&at))?;
        if matches!(link.target, Target::Missing(_)) {
            missing.get_or_insert(link);
            return None;
        }
        Some(link)
    };
    let link = found(markdown(text, at, find)).or_else(|| found(written_address(text, at, find))).or_else(|| found(quoted(text, at, find))).or_else(|| {
        let spans = spans(text, at);
        spans.into_iter().find_map(|span| parts(text, span, at).find_map(|part| found(path_in(text, part, find))))
    });
    link.or(missing)
}

/// Where an address leads. Schemes other than the web, mail and files are no link: they start other apps.
fn address(text: &str, find: Find) -> Option<Target> {
    if let Some(url) = Url::parse(text) {
        return Some(Target::Url(url));
    }
    let rest = text.get(7..).filter(|_| text[..7].eq_ignore_ascii_case("file://"))?;
    // `file://host/path`, where the host is the computer the program runs on.
    let text: Vec<char> = rest.get(rest.find('/')?..)?.chars().collect();
    path(&text, find).map(|(target, _)| target)
}

/// An address in the text. It ends at a bracket it didn't open, and before the punctuation that follows it.
fn written_address(text: &[char], at: usize, find: Find) -> Option<Link> {
    let mut from = (0..at).rev().find(|&i| ends_address(text[i])).map_or(0, |i| i + 1);
    let starts = |i: &usize| ["http://", "https://", "file://"].iter().any(|s| starts_with(&text[*i..], s));
    while let Some(start) = (from..=at).find(starts) {
        let mut depth = 0;
        let mut end = start;
        while let Some(&c) = text.get(end).filter(|c| !ends_address(**c)) {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        if at < end {
            end = start + without_punctuation(&text[start..end]);
            let target = address(&text[start..end].iter().collect::<String>(), find)?;
            return Some(Link { target, range: start..end });
        }
        from = end.max(start + 1);
    }
    None
}

fn ends_address(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`' | '|' | '\\' | '^' | '…' | '。' | '，' | '、' | '；' | '：' | '！' | '？' | '）' | '】' | '」' | '』' | '》')
}

fn starts_with(text: &[char], word: &str) -> bool {
    word.chars().enumerate().all(|(i, c)| text.get(i).is_some_and(|t| t.eq_ignore_ascii_case(&c)))
}

/// How much of `text` is left without the punctuation at its end.
fn without_punctuation(text: &[char]) -> usize {
    text.iter().rposition(|c| !matches!(c, '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' | '~')).map_or(0, |i| i + 1)
}

/// `[text](target)`, with `at` anywhere in it. The target may be an address or a path, and have a title.
fn markdown(text: &[char], at: usize, find: Find) -> Option<Link> {
    let opened = |open: char, close: char| if text[at] == open { Some(at) } else { opening(text, at, open, close) };
    // The `]` before the `(`, whether `at` is in the text or in the target.
    let after_text = opened('[', ']').and_then(|i| closing(text, i + 1, '[', ']'));
    let before_target = opened('(', ')').and_then(|i| i.checked_sub(1));
    [after_text, before_target].into_iter().flatten().find_map(|mid| {
        if text.get(mid..mid + 2)? != [']', '('] {
            return None;
        }
        let (start, end) = (opening(text, mid, '[', ']')?, closing(text, mid + 2, '(', ')')?);
        let inside: String = text[mid + 2..end].iter().collect();
        let to = inside.split(" \"").next()?.trim();
        let to = to.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or(to);
        let target = address(to, find).or_else(|| path(&to.chars().collect::<Vec<_>>(), find).map(|(target, _)| target))?;
        Some(Link { target, range: start..end + 1 })
    })
}

/// The bracket before `before` that is still open there.
fn opening(text: &[char], before: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    (0..before).rev().find(|&i| {
        let found = text[i] == open && depth == 0;
        depth += (text[i] == close) as i32 - (text[i] == open) as i32;
        found
    })
}

/// The bracket that closes the one just before `from`.
fn closing(text: &[char], from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    (from..text.len()).find(|&i| {
        let found = text[i] == close && depth == 0;
        depth += (text[i] == open) as i32 - (text[i] == close) as i32;
        found
    })
}

/// A path with spaces in quotes. One without is found as a word, since quotes end words.
fn quoted(text: &[char], at: usize, find: Find) -> Option<Link> {
    ['"', '\'', '`'].into_iter().find_map(|quote| {
        let start = text[..at].iter().rposition(|c| *c == quote)? + 1;
        let end = at + text[at..].iter().position(|c| *c == quote)?;
        let inside = &text[start..end];
        let edges = inside.first()?.is_whitespace() || inside.last()?.is_whitespace();
        if edges || !inside.iter().any(|c| c.is_whitespace()) {
            return None;
        }
        path_in(text, start..end, find)
    })
}

/// Whether the character at `i` belongs to a word: a backslash keeps a space in it, as in the shell.
fn in_word(text: &[char], i: usize) -> bool {
    let ends = text[i].is_whitespace() || matches!(text[i], '\'' | '"' | '`' | '<' | '>' | '|' | ';');
    !ends || (i > 0 && text[i - 1] == '\\')
}

/// The word at `at`, then each run of words it is in with one space between them: a path may have spaces.
/// Short runs come first, so a word that is a path is not taken for part of a longer one.
fn spans(text: &[char], at: usize) -> Vec<Range<usize>> {
    let word = |i: usize| {
        let start = (0..i).rev().take_while(|&j| in_word(text, j)).last().unwrap_or(i);
        let end = (i..text.len()).find(|&j| !in_word(text, j)).unwrap_or(text.len());
        start..end
    };
    let gap = |i: usize| i > 0 && i + 1 < text.len() && text[i].is_whitespace() && !in_word(text, i) && in_word(text, i - 1) && in_word(text, i + 1);
    let here = if in_word(text, at) {
        word(at)
    } else if gap(at) {
        word(at - 1).start..word(at + 1).end
    } else {
        return vec![];
    };
    let starts: Vec<usize> = std::iter::successors(Some(here.start), |s| s.checked_sub(1).filter(|i| gap(*i)).map(|i| word(i - 1).start)).take(WORDS).collect();
    let ends: Vec<usize> = std::iter::successors(Some(here.end), |e| Some(*e).filter(|i| gap(*i)).map(|i| word(i + 1).end)).take(WORDS).collect();
    (0..WORDS).flat_map(|n| (0..=n).filter_map(|left| Some(*starts.get(left)?..*ends.get(n - left)?)).collect::<Vec<_>>()).collect()
}

/// The parts of `span` around `at` that may be a path, from the innermost brackets, list item or value
/// outwards: `Read(src/a.rs)`, `a.rs,b.rs`, `--config=a.toml`, `app/[slug]/page.tsx`.
fn parts(text: &[char], span: Range<usize>, at: usize) -> impl Iterator<Item = Range<usize>> {
    let edge = move |i: usize, opens: &[char], closes: &[char], depth: &mut i32| {
        let c = text[i];
        let found = *depth == 0 && (opens.contains(&c) || matches!(c, ',' | '='));
        *depth += closes.contains(&c) as i32 - opens.contains(&c) as i32;
        found
    };
    const OPEN: [char; 3] = ['(', '[', '{'];
    const CLOSE: [char; 3] = [')', ']', '}'];
    let grow = move |left: usize, right: usize| {
        let (mut before, mut after) = (0, 0);
        let start = (span.start..left).rev().find(|&i| edge(i, &OPEN, &CLOSE, &mut before)).map_or(span.start, |i| i + 1);
        let end = (right..span.end).find(|&i| edge(i, &CLOSE, &OPEN, &mut after)).unwrap_or(span.end);
        start..end
    };
    std::iter::successors(Some(grow(at, at)), move |part| {
        // Past the bracket or comma each side stopped at.
        let wider = grow(part.start.saturating_sub(1), part.end + 1);
        (wider != *part).then_some(wider)
    })
    .take(DEPTH)
}

/// The path that `range` starts with, past the marks agents put before one (`@src/a.rs`, `**src/a.rs**`).
fn path_in(text: &[char], range: Range<usize>, find: Find) -> Option<Link> {
    let start = range.start + text[range.clone()].iter().take_while(|c| matches!(c, '@' | '*')).count();
    let (target, len) = path(&text[start..range.end], find)?;
    Some(Link { target, range: start..start + len })
}

/// The path `text` starts with, and how many characters it takes with its position. Ordinary words are not
/// looked for: a path has a slash, an extension or a line number.
fn path(text: &[char], find: Find) -> Option<(Target, usize)> {
    let at = (1..text.len()).find_map(|i| Some((i, position(&text[i..])?)));
    let (len, line, column, end) = match at {
        Some((i, p)) => (i, Some(p.line), p.column, i + p.len),
        None => {
            let len = without_punctuation(text);
            (len, None, None, len)
        }
    };
    let name = unescaped(&text[..len]);
    let slash = name.contains('/');
    let extension = name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.ends_with('/') && ext.starts_with(|c: char| c.is_ascii_alphabetic()) && ext.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    });
    let numbered = line.is_some() && name.contains(char::is_alphabetic);
    let only_dots = name.chars().all(|c| matches!(c, '.' | '/' | '~'));
    if only_dots || name.contains("://") || !(slash || extension || numbered) {
        return None;
    }
    let found = find(&name).or_else(|| name.contains('%').then(|| find(&percent_decoded(&name))).flatten());
    // Several words are tried together only in case such a path exists: they are not clearly one.
    let one_word = (0..len).all(|i| in_word(text, i));
    let target = match found {
        Some(path) => Target::Path { path, line, column },
        None if one_word && (slash || (extension && numbered)) => Target::Missing(name),
        None => return None,
    };
    Some((target, end))
}

struct Position {
    line: u32,
    column: Option<u32>,
    len: usize,
}

/// The position `text` starts with: `:12`, `:12:5`, `:12-20`, `(12)`, `(12,5)`, `#L12` or `#L12-L20`.
fn position(text: &[char]) -> Option<Position> {
    let number = |from: usize| {
        let digits: String = text.get(from..)?.iter().take_while(|c| c.is_ascii_digit()).collect();
        Some((digits.parse::<u32>().ok()?, from + digits.len()))
    };
    let first = *text.first()?;
    let (line, mut len) = match first {
        ':' | '(' => number(1)?,
        '#' if text.get(1) == Some(&'L') => number(2)?,
        _ => return None,
    };
    let mut column = None;
    if text.get(len) == Some(if first == '(' { &',' } else { &':' })
        && let Some((n, end)) = number(len + 1)
    {
        (column, len) = (Some(n), end);
    }
    if first == '(' {
        // `Screen Shot (1).png` is a name, not a position.
        let after = text.get(len..)?.strip_prefix(&[')'])?;
        return after.iter().all(|c| c.is_ascii_punctuation()).then_some(Position { line, column, len: len + 1 });
    }
    if matches!(text.get(len), Some('-' | '–'))
        && let Some((_, end)) = number(len + 1 + (text.get(len + 1) == Some(&'L')) as usize)
    {
        len = end;
    }
    // `10:30am` is no position.
    (!text.get(len).is_some_and(|c| c.is_alphanumeric())).then_some(Position { line, column, len })
}

/// A path as the shell reads it: the backslash before a space or a sign is not part of the name.
fn unescaped(text: &[char]) -> String {
    let escapes = |i: usize| text[i] == '\\' && text.get(i + 1).is_some_and(|c| !c.is_alphanumeric());
    (0..text.len()).filter(|&i| !escapes(i)).map(|i| text[i]).collect()
}

/// `%20` as the character it stands for.
fn percent_decoded(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        let byte = after.get(..2).filter(|_| b == b'%').and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(byte.unwrap_or(b));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Cells of a terminal next to each other, perhaps over several rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// The grid line the cells are counted from.
    top: i32,
    cols: usize,
    cells: Range<usize>,
}

impl Span {
    /// Each row it is on, as a grid line, with the columns it covers there.
    pub fn rows(&self) -> impl Iterator<Item = (i32, Range<usize>)> {
        let Span { top, cols, cells } = self;
        (cells.start / cols..cells.end.div_ceil(*cols)).map(move |row| {
            let first = row * cols;
            (top + row as i32, cells.start.max(first) - first..cells.end.min(first + cols) - first)
        })
    }
}

/// A line as its program printed it, with the rows it was wrapped over joined, and the pointer's place in it.
pub struct LogicalLine {
    text: Vec<char>,
    /// The cell each character is in, counted from the first row's start, and the end of the last row.
    cells: Vec<usize>,
    at: usize,
    /// The address the program gave the text under the pointer (OSC 8), and the characters that have it.
    hyperlink: Option<(String, Range<usize>)>,
    top: i32,
    cols: usize,
}

impl LogicalLine {
    pub fn read<T>(term: &Term<T>, point: Point) -> LogicalLine {
        let grid = term.grid();
        let cols = grid.columns();
        let (first, last) = (grid.topmost_line(), grid.bottommost_line());
        let here = point.line.clamp(first, last);
        let reach = REACH.div_ceil(cols) as i32;
        let wraps = |line: Line| grid[line][grid.last_column()].flags.contains(Flags::WRAPLINE);
        let (mut top, mut bottom) = (here, here);
        while top > first.max(here - reach) && wraps(top - 1) {
            top -= 1;
        }
        while bottom < last.min(here + reach) && wraps(bottom) {
            bottom += 1;
        }

        let (mut text, mut cells) = (vec![], vec![]);
        for line in top.0..=bottom.0 {
            for col in 0..cols {
                let cell = &grid[Line(line)][Column(col)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                for c in std::iter::once(cell.c).chain(cell.zerowidth().into_iter().flatten().copied()) {
                    text.push(c);
                    cells.push((line - top.0) as usize * cols + col);
                }
            }
        }
        let cell = (here.0 - top.0) as usize * cols + point.column.0;
        let at = cells.partition_point(|c| *c <= cell).saturating_sub(1);
        let address = |i: usize| cells.get(i).and_then(|c| grid[Line(top.0 + (c / cols) as i32)][Column(c % cols)].hyperlink());
        let hyperlink = address(at).map(|link| {
            let same = |i: &usize| address(*i).as_ref() == Some(&link);
            let start = (0..at).rev().take_while(same).last().unwrap_or(at);
            let end = (at + 1..cells.len()).take_while(same).last().unwrap_or(at) + 1;
            (link.uri().to_string(), start..end)
        });
        cells.push((bottom.0 - top.0 + 1) as usize * cols);
        LogicalLine { text, cells, at, hyperlink, top: top.0, cols }
    }

    /// The link under the pointer.
    fn link(&self, find: Find) -> Option<Link> {
        let given = self.hyperlink.as_ref().and_then(|(uri, range)| Some(Link { target: address(uri, find)?, range: range.clone() }));
        given.or_else(|| link_at(&self.text, self.at, find))
    }

    /// The cells to mark as `link`.
    fn span(&self, link: &Link) -> Option<Span> {
        let cells = *self.cells.get(link.range.start)?..*self.cells.get(link.range.end)?;
        Some(Span { top: self.top, cols: self.cols, cells })
    }
}

/// Which link is under the pointer: all that decides it, to ask the disk about away from the main thread.
pub struct Question {
    line: LogicalLine,
    /// The folders a path may start from, in the order they are tried. None when the paths on screen are
    /// another computer's: then nothing is looked for.
    from: Vec<PathBuf>,
}

impl Question {
    pub fn new(line: LogicalLine, from: Vec<PathBuf>) -> Question {
        Question { line, from }
    }

    /// The answer, when it doesn't depend on which files there are; None when it does.
    pub fn answer_at_once(&self) -> Option<Option<Link>> {
        let asked = Cell::new(false);
        let link = self.answer(&|_| {
            asked.set(true);
            false
        });
        (!asked.get()).then_some(link)
    }

    /// The answer. It waits for the disk, perhaps for minutes: a network drive may have stopped answering.
    pub fn ask_disk(&self) -> Option<Link> {
        // Nothing but a file or a folder: reading a device or a pipe might never end.
        self.answer(&|path| path.metadata().is_ok_and(|m| m.is_file() || m.is_dir()))
    }

    fn answer(&self, exists: &dyn Fn(&Path) -> bool) -> Option<Link> {
        let home = paths::home();
        self.line.link(&|name| {
            let bases = if name.starts_with(['/', '~']) { 1 } else { self.from.len() };
            self.from.iter().take(bases).map(|base| paths::resolve(base, name, &home)).find(|path| exists(path))
        })
    }

    /// Whether it has the same answer as `other`, wherever on screen the text is now.
    pub fn is(&self, other: &Question) -> bool {
        self.line.at == other.line.at && self.line.hyperlink == other.line.hyperlink && self.same_text(other)
    }

    /// Whether the pointer is still on `link`, the answer to `before`, after a move along the same text.
    pub fn still_on(&self, link: &Link, before: &Question) -> bool {
        link.range.contains(&self.line.at) && self.same_text(before)
    }

    fn same_text(&self, other: &Question) -> bool {
        self.line.text == other.line.text && self.from == other.from
    }

    /// The cells to mark as `link`.
    pub fn span(&self, link: &Link) -> Option<Span> {
        self.line.span(link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::GridSize;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    const FILES: [&str; 17] = [
        "src/app.ts",
        "src/components",
        "src/components/Header.tsx",
        "README.md",
        ".gitignore",
        "Makefile",
        "/etc/hosts",
        "~/notes/todo.md",
        "My File.txt",
        "docs/My Notes/to do list.md",
        "/tmp/Screenshot 2026-12-15 at 10.30.12\u{202f}AM.png",
        "Screen Shot (1).png",
        "app/[slug]/page.tsx",
        "app/(group)/layout.tsx",
        "src/日本.rs",
        "/abs/a b.rs",
        "node_modules/react@18.2.0/index.js",
    ];

    fn find(name: &str) -> Option<PathBuf> {
        FILES.contains(&name.trim_end_matches('/')).then(|| PathBuf::from(name))
    }

    /// What is at the character after `‸` in `marked`: the text it covers, and where it leads.
    fn at(marked: &str) -> Option<(String, Target)> {
        let at = marked.chars().position(|c| c == '‸').expect("a pointer");
        let text: Vec<char> = marked.chars().filter(|c| *c != '‸').collect();
        let link = link_at(&text, at, &find)?;
        Some((text[link.range].iter().collect(), link.target))
    }

    #[track_caller]
    fn url(marked: &str, covers: &str, to: &str) {
        assert_eq!(at(marked), Some((covers.into(), Target::Url(Url(to.into())))), "{marked}");
    }

    #[track_caller]
    fn file(marked: &str, covers: &str, to: &str, line: Option<u32>, column: Option<u32>) {
        assert_eq!(at(marked), Some((covers.into(), Target::Path { path: to.into(), line, column })), "{marked}");
    }

    /// No link to follow: nothing at all, or a path that isn't there.
    #[track_caller]
    fn nothing(marked: &str) {
        let got = at(marked);
        assert!(matches!(got, None | Some((_, Target::Missing(_)))), "{marked}: {got:?}");
    }

    #[test]
    fn web_addresses_end_before_the_punctuation_around_them() {
        for (marked, to) in [
            ("see https://git‸hub.com/Nirmitee-tech/tern.", "https://github.com/Nirmitee-tech/tern"),
            ("‸http://localhost:3000", "http://localhost:3000"),
            ("(https://example.com/‸a)", "https://example.com/a"),
            ("at https://example.com/a?b=1&c=2#‸d, then", "https://example.com/a?b=1&c=2#d"),
            ("<https://exam‸ple.com>", "https://example.com"),
            ("{\"url\":\"https://exam‸ple.com/x\",\"n\":1}", "https://example.com/x"),
            ("'https://exam‸ple.com/x'", "https://example.com/x"),
            ("**https://exam‸ple.com/x**", "https://example.com/x"),
            ("https://en.wikipedia.org/wiki/Rust_(lang‸uage)", "https://en.wikipedia.org/wiki/Rust_(language)"),
            ("(see https://en.wikipedia.org/wiki/Rust_(lang‸uage)).", "https://en.wikipedia.org/wiki/Rust_(language)"),
            ("http://[::‸1]:8080/x", "http://[::1]:8080/x"),
            ("HTTPS://EXAM‸PLE.COM", "HTTPS://EXAMPLE.COM"),
            ("https://web.archive.org/web/https://exam‸ple.com/", "https://web.archive.org/web/https://example.com/"),
            ("请看 https://example.com/‸a。", "https://example.com/a"),
        ] {
            url(marked, to, to);
        }
        nothing("‸(https://example.com)");
        nothing("ftp://exam‸ple.com/x");
        nothing("https:/‸/");
        nothing("javascript:ale‸rt(1)");
    }

    #[test]
    fn only_safe_addresses_are_made() {
        assert!(Url::parse("https://example.com").is_some_and(|u| u.is_web()));
        assert!(Url::parse("mailto:a@example.com").is_some_and(|u| !u.is_web()));
        for bad in [
            "-a Calculator",
            "file:///etc/hosts",
            "https://-x",
            "https:example.com",
            "https://a b",
            "https://a\n-b",
            "javascript:alert(1)",
            "x-apple.systempreferences:",
            "http://",
            "/bin/ls",
            "",
        ] {
            assert_eq!(Url::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn markdown_links_lead_to_their_target() {
        let tern = "https://github.com/Nirmitee-tech/tern";
        for marked in [
            "[Te‸rn](https://github.com/Nirmitee-tech/tern)",
            "[Tern](https://git‸hub.com/Nirmitee-tech/tern)",
            "‸[Tern](https://github.com/Nirmitee-tech/tern)",
        ] {
            url(&format!("see {marked}."), &marked.replace('‸', ""), tern);
        }
        url("[a](https://a.com)[b](https://b‸.com)", "[b](https://b.com)", "https://b.com");
        url("[a](https://a‸.com \"A title\")", "[a](https://a.com \"A title\")", "https://a.com");
        file("[Header.tsx:42](src/components/Hea‸der.tsx#L42)", "[Header.tsx:42](src/components/Header.tsx#L42)", "src/components/Header.tsx", Some(42), None);
        file("[n‸otes](<My File.txt>)", "[notes](<My File.txt>)", "My File.txt", None, None);
        file("[n‸otes](My%20File.txt)", "[notes](My%20File.txt)", "My File.txt", None, None);
        assert_eq!(at("[go‸ne](src/gone.rs)"), Some(("[gone](src/gone.rs)".into(), Target::Missing("src/gone.rs".into()))));
        // An index and a call, as in code.
        nothing("handlers[‸0](event)");
    }

    #[test]
    fn paths_with_positions() {
        let header = "src/components/Header.tsx";
        file("src/components/Hea‸der.tsx", header, header, None, None);
        file("error in src/components/Header.tsx:4‸2:5: no", "src/components/Header.tsx:42:5", header, Some(42), Some(5));
        file("src/components/Hea‸der.tsx:42.", "src/components/Header.tsx:42", header, Some(42), None);
        file("src/app‸.ts(12,5): error TS1", "src/app.ts(12,5)", "src/app.ts", Some(12), Some(5));
        file("src/app.ts(1‸2,5): error TS1", "src/app.ts(12,5)", "src/app.ts", Some(12), Some(5));
        file("(src/app‸.ts:12)", "src/app.ts:12", "src/app.ts", Some(12), None);
        file("src/app‸.ts:12-20", "src/app.ts:12-20", "src/app.ts", Some(12), None);
        file("src/app‸.ts#L12-L20", "src/app.ts#L12-L20", "src/app.ts", Some(12), None);
        // grep -n puts the line's text right after its number.
        file("src/app‸.ts:12:const x = 1", "src/app.ts:12", "src/app.ts", Some(12), None);
        nothing("src/app.ts:12:con‸st x = 1");
        file("Make‸file:3: *** missing separator", "Makefile:3", "Makefile", Some(3), None);
        file("cat /etc/ho‸sts", "/etc/hosts", "/etc/hosts", None, None);
        file("open ~/notes/to‸do.md", "~/notes/todo.md", "~/notes/todo.md", None, None);
        file("M  .gitig‸nore", ".gitignore", ".gitignore", None, None);
        file("in src/components‸/.", "src/components/", "src/components/", None, None);
    }

    #[test]
    fn paths_in_the_marks_agents_put_around_them() {
        for marked in [
            "⏺ Read(src/ap‸p.ts)",
            "@src/ap‸p.ts",
            "**src/ap‸p.ts**",
            "`src/ap‸p.ts`",
            "--entry=src/ap‸p.ts",
            "{src/ap‸p.ts}",
            "README.md,src/ap‸p.ts,x",
            "see src/ap‸p.ts!",
        ] {
            file(marked, "src/app.ts", "src/app.ts", None, None);
        }
        for marked in ["Read(ap‸p/[slug]/page.tsx)", "app/[sl‸ug]/page.tsx"] {
            file(marked, "app/[slug]/page.tsx", "app/[slug]/page.tsx", None, None);
        }
        file("app/(gr‸oup)/layout.tsx", "app/(group)/layout.tsx", "app/(group)/layout.tsx", None, None);
        file("at node_modules/react@18.2.0/ind‸ex.js:1:2", "node_modules/react@18.2.0/index.js:1:2", "node_modules/react@18.2.0/index.js", Some(1), Some(2));
    }

    #[test]
    fn paths_with_spaces() {
        for marked in ["open 'My Fi‸le.txt' now", "open \"My‸ File.txt\"", "wrote M‸y File.txt today", "wrote My File.tx‸t today"] {
            file(marked, "My File.txt", "My File.txt", None, None);
        }
        file("cat My\\ Fi‸le.txt", "My\\ File.txt", "My File.txt", None, None);
        file("cat Screen\\ Shot\\ \\(1\\).p‸ng", "Screen\\ Shot\\ \\(1\\).png", "Screen Shot (1).png", None, None);
        file("see Screen Sh‸ot (1).png", "Screen Shot (1).png", "Screen Shot (1).png", None, None);
        file("in docs/My Notes/to‸ do list.md:7 it says", "docs/My Notes/to do list.md:7", "docs/My Notes/to do list.md", Some(7), None);
        let shot = "/tmp/Screenshot 2026-12-15 at 10.30.12\u{202f}AM.png";
        file("saved /tmp/Screenshot 2026-12-15 a‸t 10.30.12\u{202f}AM.png", shot, shot, None, None);
        // Two spaces are columns, not a name.
        nothing("My‸  File.txt");
        nothing("wrote‸ My File.txt");
    }

    #[test]
    fn ordinary_text_is_no_link() {
        for marked in [
            "yes and‸/or no",
            "e.‸g. this",
            "version 1.2‸.3",
            "v0.5‸.1",
            "at 10:3‸0",
            "a.m‸. or",
            "Node‸.js",
            "example‸.com",
            "s‸rc",
            "‸~",
            "‸..",
            "‸./",
            "//‸ note",
            "n/‸a",
            "localhost:30‸00",
            "  ‸  ",
        ] {
            nothing(marked);
        }
        assert_eq!(at("local‸host:3000"), None, "no path is named");
        assert_eq!(at("the 12‸:30 train"), None);
    }

    #[test]
    fn a_clear_path_that_is_not_there_is_missing() {
        let missing = |name: &str| Some(Target::Missing(name.into()));
        assert_eq!(at("src/go‸ne.rs:3").map(|l| l.1), missing("src/gone.rs"));
        assert_eq!(at("Update(src/go‸ne.rs)").map(|l| l.1), missing("src/gone.rs"));
        assert_eq!(at("gone‸.rs:3").map(|l| l.1), missing("gone.rs"));
        assert_eq!(at("gone‸.rs").map(|l| l.1), None, "a name alone may be anything");
        assert_eq!(at("th‸e src/gone.rs").map(|l| l.1), None, "a word beside it is not it");
        assert_eq!(at("‸(https://example.com)").map(|l| l.1), None);
    }

    #[test]
    fn only_text_around_the_pointer_that_looks_like_a_path_is_looked_for() {
        let asked = |marked: &str| {
            let at = marked.chars().position(|c| c == '‸').expect("a pointer");
            let text: Vec<char> = marked.chars().filter(|c| *c != '‸').collect();
            let names = std::cell::RefCell::new(vec![]);
            link_at(&text, at, &|name| {
                names.borrow_mut().push(name.to_string());
                None
            });
            names.into_inner()
        };
        assert_eq!(asked("just some wor‸ds in a line"), [""; 0]);
        assert_eq!(asked("src/a.rs  wo‸rd"), [""; 0]);
        assert_eq!(asked("a/b  src/a‸.rs  c/d"), ["src/a.rs"]);
        assert!(asked("a/1 a/2 a/3 a/4 a/5 a/6 a/‸7 a/8 a/9 a/10 a/11 a/12 a/13").len() <= WORDS * (WORDS + 1) / 2);
    }

    /// A terminal `cols` wide after `bytes` were printed to it.
    fn term(cols: u16, bytes: &str) -> Term<VoidListener> {
        let size = GridSize { cols, rows: 6, cell_w: 8., cell_h: 16. };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut term, bytes.as_bytes());
        term
    }

    type Rows = Vec<(i32, Range<usize>)>;

    fn under(term: &Term<VoidListener>, line: i32, col: usize) -> Option<(Target, Rows)> {
        let line = LogicalLine::read(term, Point::new(Line(line), Column(col)));
        let link = line.link(&find)?;
        let rows = line.span(&link)?.rows().collect();
        Some((link.target, rows))
    }

    fn to_url(to: &str) -> Target {
        Target::Url(Url(to.into()))
    }

    #[test]
    fn a_wrapped_link_is_one_link_from_any_of_its_rows() {
        let t = term(10, "go https://example.com/abcdef now\r\nhttps://b.c");
        let whole = Some((to_url("https://example.com/abcdef"), vec![(0, 3..10), (1, 0..10), (2, 0..9)]));
        assert_eq!(under(&t, 0, 3), whole);
        assert_eq!(under(&t, 1, 4), whole);
        assert_eq!(under(&t, 2, 8), whole);
        assert_eq!(under(&t, 0, 1), None);
        // Printed as two lines: not joined.
        let t = term(10, "https://a.\r\nbc/d");
        assert_eq!(under(&t, 0, 2), Some((to_url("https://a"), vec![(0, 0..9)])));
        // A link that ends where its row does.
        let t = term(10, "http://a.b\r\nnext");
        assert_eq!(under(&t, 0, 9), Some((to_url("http://a.b"), vec![(0, 0..10)])));
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let path = |to: &str| Target::Path { path: to.into(), line: None, column: None };
        // 日 and 本 are at columns 4 and 6; the pointer is on the second half of 日, then past them.
        for col in [0, 5, 8, 10] {
            assert_eq!(under(&term(20, "src/日本.rs ok"), 0, col), Some((path("src/日本.rs"), vec![(0, 0..11)])), "column {col}");
        }
        assert_eq!(under(&term(20, "日本 https://a.b/c"), 0, 5), Some((to_url("https://a.b/c"), vec![(0, 5..18)])));
        assert_eq!(under(&term(20, "日本 https://a.b/c"), 0, 3), None);
        // 日 doesn't fit in the first row's last cell, so it wraps whole.
        assert_eq!(under(&term(5, "src/日本.rs"), 0, 1), Some((path("src/日本.rs"), vec![(0, 0..5), (1, 0..5), (2, 0..2)])));
    }

    #[test]
    fn hyperlinks_win_over_the_text_and_open_only_safe_schemes() {
        let link = |uri: &str, text: &str| format!("a \x1b]8;;{uri}\x1b\\{text}\x1b]8;;\x1b\\ b");
        let under = |uri: &str, text: &str| under(&term(40, &link(uri, text)), 0, 4);
        assert_eq!(under("https://example.com/x", "the docs"), Some((to_url("https://example.com/x"), vec![(0, 2..10)])));
        assert_eq!(under("mailto:a@b.c", "write to us"), Some((to_url("mailto:a@b.c"), vec![(0, 2..13)])));
        assert_eq!(under("https://example.com/x", "src/app.ts").map(|l| l.0), Some(to_url("https://example.com/x")));
        let path = |line| Target::Path { path: "/abs/a b.rs".into(), line, column: None };
        assert_eq!(under("file:///abs/a%20b.rs", "that file").map(|l| l.0), Some(path(None)));
        assert_eq!(under("file://my-mac.local/abs/a%20b.rs#L12", "that file").map(|l| l.0), Some(path(Some(12))));
        for bad in ["javascript:alert(1)", "ssh://host", "x-man-page://ls", "file:", "-a"] {
            assert_eq!(under(bad, "click here"), None, "{bad}");
        }
        // Text that says where it leads still does.
        assert_eq!(under("vscode://file/x", "src/app.ts").map(|l| l.0), Some(Target::Path { path: "src/app.ts".into(), line: None, column: None }));
        // Two links side by side are two links.
        let t = term(40, "\x1b]8;;https://a.b\x1b\\one\x1b]8;;https://c.d\x1b\\two\x1b]8;;\x1b\\");
        assert_eq!(super::tests::under(&t, 0, 1), Some((to_url("https://a.b"), vec![(0, 0..3)])));
        assert_eq!(super::tests::under(&t, 0, 3), Some((to_url("https://c.d"), vec![(0, 3..6)])));
    }

    fn question(text: &str, col: usize, from: &[&Path]) -> Question {
        let line = LogicalLine::read(&term(40, text), Point::new(Line(0), Column(col)));
        Question::new(line, from.iter().map(|p| p.to_path_buf()).collect())
    }

    #[test]
    fn only_what_may_be_a_path_needs_the_disk() {
        let here = [Path::new("/nowhere")];
        assert_eq!(question("see https://a.b/c now", 8, &here).answer_at_once().flatten().map(|l| l.target), Some(to_url("https://a.b/c")));
        assert_eq!(question("plain words", 2, &here).answer_at_once(), Some(None));
        assert_eq!(question("src/app.ts", 2, &here).answer_at_once(), None);
        // Another computer's paths are not looked for here.
        assert_eq!(question("src/app.ts", 2, &[]).answer_at_once().flatten().map(|l| l.target), Some(Target::Missing("src/app.ts".into())));
    }

    #[test]
    fn a_path_is_looked_for_in_each_folder_in_turn() {
        let dir = std::env::temp_dir().join(format!("tern-links-{}-{}", std::process::id(), crate::store::new_id()));
        let (first, second) = (dir.join("first"), dir.join("second"));
        for file in [first.join("a.rs"), second.join("a.rs"), second.join("b.rs")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let answer = |name: &str| question(name, 0, &[&first, &second]).ask_disk().map(|l| l.target);
        let path = |path| Some(Target::Path { path, line: None, column: None });
        assert_eq!(answer("a.rs"), path(first.join("a.rs")));
        assert_eq!(answer("b.rs"), path(second.join("b.rs")));
        assert_eq!(answer("c.rs"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_answer_is_for_one_place_in_one_text() {
        let here = [Path::new("/nowhere")];
        let first = question("src/app.ts ok", 2, &here);
        let link = Link { target: Target::Missing("src/app.ts".into()), range: 0..10 };
        assert!(first.is(&question("src/app.ts ok", 2, &here)));
        assert!(!first.is(&question("src/app.ts ok", 3, &here)));
        assert!(!first.is(&question("src/app.ts no", 2, &here)));
        assert!(!first.is(&question("src/app.ts ok", 2, &[])));
        assert!(question("src/app.ts ok", 9, &here).still_on(&link, &first));
        assert!(!question("src/app.ts ok", 11, &here).still_on(&link, &first));
        assert!(!question("src/app.rs ok", 9, &here).still_on(&link, &first));
    }

    #[test]
    fn a_point_that_scrolled_away_is_held_to_the_text() {
        let t = term(10, "src/app.ts");
        assert!(under(&t, -50, 3).is_some());
        assert!(under(&t, 50, 300).is_none());
    }
}
