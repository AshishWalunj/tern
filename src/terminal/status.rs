//! What the program in a terminal says it is doing, for the dots on tabs and projects. Claude Code,
//! Codex and any other program can say it with the Program Status Protocol, OSC 7501
//! (https://www.superlogical.com/rex/docs/build/program-status). alacritty_terminal ignores that
//! sequence, so it is picked out of the terminal's output on its way there.

use std::io::{self, Read};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite, Pty};
use memchr::memmem;
use polling::{PollMode, Poller};

use super::Listener;

/// What a terminal's program last said it is doing. A running program or printed output says
/// nothing about it, so without a report a terminal is idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// At rest, or it never said: shown as nothing.
    #[default]
    Idle,
    Working,
    /// Can't go on until the user answers or approves something.
    Waiting,
    Done,
    Failed,
}

impl Status {
    /// News until its terminal is looked at, rather than something still going on.
    pub fn is_over(self) -> bool {
        matches!(self, Status::Done | Status::Failed)
    }

    /// For a tooltip, or None when there is nothing to say.
    pub fn label(self) -> Option<&'static str> {
        Some(match self {
            Status::Idle => return None,
            Status::Working => "working",
            Status::Waiting => "waiting for you",
            Status::Done => "finished",
            Status::Failed => "failed",
        })
    }
}

/// How many of a project's terminals are in each state with a dot, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally(pub [(Status, usize); 4]);

impl Tally {
    /// Each terminal has a dot of its own up to this many; past it, each state has one and a count.
    pub const MOST_DOTS: usize = 3;

    pub fn of(statuses: impl Iterator<Item = Status>) -> Self {
        let mut tally = [Status::Waiting, Status::Failed, Status::Working, Status::Done].map(|s| (s, 0));
        for status in statuses {
            tally.iter_mut().filter(|(s, _)| *s == status).for_each(|(_, n)| *n += 1);
        }
        Tally(tally)
    }

    pub fn total(&self) -> usize {
        self.0.iter().map(|(_, n)| n).sum()
    }

    /// For a project's square, which has no room for every state's count: only what is still going
    /// on, if anything is.
    pub fn for_square(self) -> Self {
        let going_on = Tally(self.0.map(|(s, n)| (s, if s.is_over() { 0 } else { n })));
        if self.total() > Self::MOST_DOTS && going_on.total() > 0 { going_on } else { self }
    }

    /// `tip` followed by what the dots say, such as "1 waiting for you, 2 working".
    pub fn add_to(&self, tip: String) -> String {
        let said: Vec<String> = self.0.iter().filter(|(_, n)| *n > 0).filter_map(|(s, n)| Some(format!("{n} {}", s.label()?))).collect();
        if said.is_empty() { tip } else { format!("{tip}  ·  {}", said.join(", ")) }
    }
}

/// The latest report, left by the thread that reads the terminal for its view to take.
#[derive(Clone, Default)]
pub struct News(Arc<Mutex<Option<Status>>>);

impl News {
    fn put(&self, status: Status) {
        if let Ok(mut news) = self.0.lock() {
            *news = Some(status);
        }
    }

    /// The report that came since this was last asked, if any.
    pub fn take(&self) -> Option<Status> {
        self.0.lock().ok()?.take()
    }
}

// ---------- reading reports ----------

const START: &[u8] = b"\x1b]7501;";
const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// The longest sequence the protocol allows. A longer one is dropped, so output that begins like a
/// report and never ends isn't kept.
const LONGEST: usize = 4096;
/// Room kept for the next report: most are under 100 bytes, and one with a message can be thousands.
const KEPT: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Report {
    /// The program asks whether its reports are understood. Claude Code sends none without an answer.
    Query,
    Status(Status),
}

/// The answer to a query: these states and kinds, as the protocol lists them.
const ANSWER: &str = "\x1b]7501;?\x1b\\";

/// Finds reports in a terminal's output, also when one is split between two reads.
#[derive(Default)]
struct Scanner {
    /// The sequence under way. Nothing is allocated for it until one begins.
    held: Vec<u8>,
}

impl Scanner {
    /// Every byte a terminal prints comes through here, so output with no report in it costs one
    /// search and is neither copied nor looked at byte by byte.
    fn feed(&mut self, bytes: &[u8], mut on: impl FnMut(Report)) {
        let mut rest = bytes;
        loop {
            if self.held.is_empty() {
                // To the next report, or to the end, where one may have begun.
                let next = memmem::find(rest, START).unwrap_or_else(|| rest.len() - begun(rest));
                rest = &rest[next..];
            }
            let Some((&byte, after)) = rest.split_first() else { return };
            rest = after;
            self.push(byte, &mut on);
        }
    }

    fn push(&mut self, byte: u8, on: &mut impl FnMut(Report)) {
        let goes_on = match START.get(self.held.len()) {
            Some(&expected) => byte == expected,
            None => byte >= b' ' && self.held.len() < LONGEST,
        };
        if goes_on {
            self.held.push(byte);
            return;
        }
        // BEL ends it, or ESC \.
        if matches!(byte, BEL | ESC)
            && let Some(body) = self.held.get(START.len()..)
        {
            parse(body).into_iter().for_each(on);
        }
        self.held.clear();
        self.held.shrink_to(KEPT);
        if byte == ESC {
            // It may begin the next one.
            self.held.push(byte);
        }
    }
}

/// How many bytes at the end of `bytes` may be the beginning of a report.
fn begun(bytes: &[u8]) -> usize {
    (1..START.len()).rev().find(|&n| bytes.ends_with(&START[..n])).unwrap_or(0)
}

/// Reads what is between `ESC ] 7501 ;` and its end: `?`, or `key=value` pairs separated by colons,
/// where pairs that aren't understood are skipped.
fn parse(body: &[u8]) -> Option<Report> {
    let body = std::str::from_utf8(body).ok()?;
    if body.trim() == "?" {
        return Some(Report::Query);
    }
    let mut status = None;
    for (key, value) in body.split(':').filter_map(|pair| pair.split_once('=')) {
        match (key.trim(), value.trim()) {
            // About a part of the program, such as one of its background tasks: a terminal has one
            // dot, for the program as a whole.
            ("id", _) => return None,
            ("state", state) => status = Some(state),
            _ => {}
        }
    }
    Some(Report::Status(match status? {
        "idle" | "clear" => Status::Idle,
        "working" => Status::Working,
        "blocked" => Status::Waiting,
        "done" => Status::Done,
        "error" => Status::Failed,
        _ => return None,
    }))
}

// ---------- the pty ----------

/// A terminal's pty that looks for reports in what is read from it. The bytes are passed on as they
/// are, and everything but reading goes straight to the pty.
pub struct ReportingPty {
    pty: Pty,
    scanner: Scanner,
    news: News,
    listener: Listener,
}

impl ReportingPty {
    pub fn new(pty: Pty, news: News, listener: Listener) -> Self {
        ReportingPty { pty, scanner: Scanner::default(), news, listener }
    }
}

impl Read for ReportingPty {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.pty.reader().read(buf)?;
        self.scanner.feed(&buf[..n], |report| match report {
            // Sent before the engine sees these bytes, so before it answers anything asked after
            // this: a program takes an answer to its next question (`CSI c`) as a no to this one.
            Report::Query => self.listener.send_event(Event::PtyWrite(ANSWER.into())),
            Report::Status(status) => self.news.put(status),
        });
        Ok(n)
    }
}

impl EventedReadWrite for ReportingPty {
    type Reader = Self;
    type Writer = <Pty as EventedReadWrite>::Writer;

    unsafe fn register(&mut self, poll: &Arc<Poller>, interest: polling::Event, mode: PollMode) -> io::Result<()> {
        // SAFETY: the caller keeps this pty until it is deregistered, and so the one inside it.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, interest: polling::Event, mode: PollMode) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl EventedPty for ReportingPty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for ReportingPty {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reports(reads: &[&[u8]]) -> Vec<Report> {
        let mut scanner = Scanner::default();
        let mut found = vec![];
        for read in reads {
            scanner.feed(read, |r| found.push(r));
        }
        found
    }

    fn statuses(output: &[u8]) -> Vec<Status> {
        let status = |r| match r {
            Report::Status(s) => s,
            Report::Query => panic!("not a status"),
        };
        reports(&[output]).into_iter().map(status).collect()
    }

    /// Joined from recordings of what Claude Code 2.1.347 sent, with its titles: started, a prompt, a permission asked for and
    /// given, finished, another prompt stopped with Escape, quit.
    const CLAUDE: &[u8] = b"\x1b]0;\xe2\x9c\xb3 Claude Code\x07\x1b]7501;?\x07\x1b[c\
        \x1b]7501;state=idle:app=claude-code\x07\x1b]0;Claude Code\x07\
        \x1b]7501;state=working:app=claude-code\x07\x1b]0;Touch made.txt\x07\
        \x1b]7501;state=blocked:app=claude-code:kind=permission:msg=YXBwcm92ZSBCYXNoOiB0b3VjaCBtYWRlLnR4dA==\x07\
        \x1b]7501;state=working:app=claude-code\x07\
        \x1b]7501;state=done:app=claude-code\x07\
        \x1b]7501;state=working:app=claude-code\x07\
        \x1b]7501;state=idle:app=claude-code\x07\
        \x1b]7501;state=clear\x07\x1b]0;\x07";

    /// The same for Codex 0.177.4, which asks nothing. Its title spins while it starts, before any
    /// prompt, and it says it is idle.
    const CODEX: &[u8] = b"\x1b]0;project\x07\x1b]7501;state=idle:app=codex\x1b\\\x1b]0;\xe2\xa0\xb9 project\x07\
        \x1b]7501;state=working:app=codex\x1b\\\x1b]0;[ ! ] Action Required | project\x07\
        \x1b]7501;state=blocked:app=codex:kind=permission\x1b\\\
        \x1b]7501;state=working:app=codex\x1b\\\
        \x1b]7501;state=done:app=codex\x1b\\\
        \x1b]7501;state=idle:app=codex\x1b\\\
        \x1b]7501;state=working:app=codex\x1b\\\
        \x1b]7501;state=idle:app=codex\x1b\\\x1b]0;\x07\x1b]7501;state=clear\x1b\\";

    #[test]
    fn follows_claude_code_and_codex() {
        use Status::*;
        let claude = reports(&[CLAUDE]);
        assert_eq!(claude[0], Report::Query);
        let states = [Idle, Working, Waiting, Working, Done, Working, Idle, Idle].map(Report::Status);
        assert_eq!(claude[1..], states);
        assert_eq!(statuses(CODEX), [Idle, Working, Waiting, Working, Done, Idle, Working, Idle, Idle]);
    }

    #[test]
    fn a_report_split_between_reads_is_found_wherever_it_is_split() {
        for output in [CLAUDE, CODEX] {
            let whole = reports(&[output]);
            for at in 0..=output.len() {
                let (a, b) = output.split_at(at);
                assert_eq!(reports(&[a, b]), whole, "split at {at}");
            }
            let bytes: Vec<&[u8]> = output.chunks(1).collect();
            assert_eq!(reports(&bytes), whole, "a byte at a time");
        }
    }

    #[test]
    fn an_unfinished_report_is_dropped() {
        let mut scanner = Scanner::default();
        let mut found = vec![];
        scanner.feed(b"plain output\r\n", |r| found.push(r));
        assert_eq!(scanner.held.capacity(), 0, "nothing is kept until one begins");
        scanner.feed(b"\x1b]7501;state=working:msg=", |r| found.push(r));
        let more = vec![b'A'; 1 << 20];
        for _ in 0..4 {
            scanner.feed(&more, |r| found.push(r));
        }
        assert_eq!((scanner.held.len(), found.len()), (0, 0));
        assert!(scanner.held.capacity() <= KEPT, "{}", scanner.held.capacity());
        scanner.feed(b"\x07\x1b]7501;state=done\x07", |r| found.push(r));
        assert_eq!(found, [Report::Status(Status::Done)], "and the next one is read");
        // A program stopped in the middle of one: what is printed next is not part of it.
        assert_eq!(statuses(b"\x1b]7501;state=working\r\n$ \x07"), []);
        assert_eq!(statuses(b"\x1b]7501;state=wor\x1b]7501;state=done\x07"), [Status::Done]);
    }

    #[test]
    fn a_long_report_is_read_and_its_room_given_back() {
        /// A report that the user is waited for, `len` bytes long before its end.
        fn blocked(len: usize, end: &[u8]) -> Vec<u8> {
            let start = b"\x1b]7501;state=blocked:kind=permission:msg=";
            [start.as_slice(), &vec![b'A'; len - start.len()], end].concat()
        }
        for end in [b"\x07".as_slice(), b"\x1b\\"] {
            let report = blocked(3300, end);
            for at in 0..=report.len() {
                let (a, b) = report.split_at(at);
                assert_eq!(reports(&[a, b]), [Report::Status(Status::Waiting)], "split at {at}");
            }
        }
        assert_eq!(statuses(&blocked(LONGEST, b"\x07")), [Status::Waiting]);
        assert_eq!(statuses(&blocked(LONGEST + 1, b"\x07")), []);
        let mut scanner = Scanner::default();
        scanner.feed(&blocked(3300, b"\x07"), |_| ());
        assert!(scanner.held.capacity() <= KEPT, "{}", scanner.held.capacity());
    }

    #[test]
    fn what_is_not_understood_is_skipped() {
        assert_eq!(statuses(b"\x1b]7501;state=working\x07text\x1b]7501;state=done\x1b\\"), [Status::Working, Status::Done], "two in one read");
        assert_eq!(statuses(b"\x1b]7501; later=1 : =:junk::state = blocked :progress=40\x07"), [Status::Waiting]);
        assert_eq!(statuses(b"\x1b]7501;state=working:state=error\x07"), [Status::Failed], "the last one counts");
        for nothing in [
            b"\x1b]7501;state=paused\x07".as_slice(),
            b"\x1b]7501;app=claude-code\x07",
            b"\x1b]7501;\x07",
            b"\x1b]7501;state=\xff\x07",
            b"\x1b]7501;state=working:id=build/test\x07",
            b"\x1b]7501;state=clear:id=build\x07",
            b"\x1b]0;state=working\x07\x1b]750;state=working\x07\x1b[31m]7501;state=working\x07",
            b"\x1b]0;\xe2\x97\x90 Claude Code\x07\x1b]9;4;3\x07\x07",
        ] {
            assert_eq!(statuses(nothing), [], "{}", nothing.escape_ascii());
        }
    }

    #[test]
    fn a_projects_terminals_are_counted_by_state() {
        use Status::*;
        let tally = Tally::of([Working, Idle, Done, Working, Waiting].into_iter());
        assert_eq!(tally.0, [(Waiting, 1), (Failed, 0), (Working, 2), (Done, 1)]);
        assert_eq!(tally.total(), 4, "an idle one has no dot");
        assert_eq!(tally.add_to("~/app".into()), "~/app  ·  1 waiting for you, 2 working, 1 finished");
        assert_eq!(tally.for_square().0, [(Waiting, 1), (Failed, 0), (Working, 2), (Done, 0)], "four dots are too many for a square");
        let over = Tally::of([Done; 5].into_iter());
        assert_eq!(over.for_square(), over);
        assert_eq!(Tally::of([Idle, Idle].into_iter()).add_to("~/app".into()), "~/app");
    }
}
