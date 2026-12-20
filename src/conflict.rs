//! A file git couldn't merge: which kind of conflict it is, what the editor shows for it, and
//! the text that keeping one side of each conflict leaves. Reading never changes the file or
//! stages it: only Save and the buttons that say what they do change anything.

use std::path::Path;

use gpui_kit::component::diff::{DiffConflict, DiffConflictResolution, DiffFile};

use crate::git::{self, Code, FileStatus, Stopped};

/// Text files up to this size are read for their conflicts, as the editor opens them.
const MAX_TEXT: u64 = 10 * 1024 * 1024;

/// How the two sides disagree about a file, from git's two letters for it: what the current
/// side did to it, then what the incoming side did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// UU: both changed it, and the file holds both versions between markers.
    BothChanged,
    /// AA: both added a file of this name.
    BothAdded,
    /// DD: both deleted it, as when each side renamed it differently.
    BothDeleted,
    /// DU: the incoming side's changed file is in the folder.
    DeletedByCurrent,
    /// UD: the current side's changed file is in the folder.
    DeletedByIncoming,
    /// AU: only the current side has a file of this name (the other half of a rename).
    OnlyCurrent,
    /// UA: only the incoming side has it.
    OnlyIncoming,
}

impl Kind {
    pub fn of(f: &FileStatus) -> Option<Kind> {
        if f.kind != git::Kind::Conflict {
            return None;
        }
        Some(match (f.index, f.worktree) {
            (Code::Added, Code::Added) => Kind::BothAdded,
            (Code::Deleted, Code::Deleted) => Kind::BothDeleted,
            (Code::Deleted, _) => Kind::DeletedByCurrent,
            (_, Code::Deleted) => Kind::DeletedByIncoming,
            (Code::Added, _) => Kind::OnlyCurrent,
            (_, Code::Added) => Kind::OnlyIncoming,
            _ => Kind::BothChanged,
        })
    }

    /// git writes both versions into the file, between markers, when it is text.
    fn has_markers(self) -> bool {
        matches!(self, Kind::BothChanged | Kind::BothAdded)
    }

    /// "Deleted in main, changed in feature": the sides by name when a merge or rebase says
    /// which they are.
    pub fn describe(self, stopped: Option<&Stopped>) -> String {
        let (cur, inc) = stopped.map(Stopped::sides).unwrap_or_else(|| ("the current side".into(), "the incoming side".into()));
        match self {
            Kind::BothChanged => format!("Changed in {cur} and in {inc}"),
            Kind::BothAdded => format!("Added in {cur} and in {inc}"),
            Kind::BothDeleted => format!("Deleted in {cur} and in {inc}"),
            Kind::DeletedByCurrent => format!("Deleted in {cur}, changed in {inc}"),
            Kind::DeletedByIncoming => format!("Changed in {cur}, deleted in {inc}"),
            Kind::OnlyCurrent => format!("Under this name only in {cur}"),
            Kind::OnlyIncoming => format!("Under this name only in {inc}"),
        }
    }
}

/// What a conflict tab shows for a file, as last read from git and the disk.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// git no longer calls the file unmerged: it was staged, or its merge was finished or aborted.
    Resolved,
    /// Both versions are in the file between markers: its text.
    Marked(String),
    /// No markers are left in the file (edited by hand, or choices saved): it waits to be staged.
    Unmarked,
    /// Markers Tern can't follow, and why.
    Unreadable(String),
    /// Not text Tern shows (binary, another encoding, too big): one side is taken whole.
    NotText,
    /// There are no two versions in the file to choose lines from: a side deleted it, or has it
    /// under another name. `here` when a file of this name is in the folder.
    OneSided { kind: Kind, here: bool },
}

/// A conflicted file as last read, with the merge or rebase it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub state: State,
    pub stopped: Option<Stopped>,
}

enum OnDisk {
    Missing,
    Text(String),
    NotText,
}

fn on_disk(path: &Path) -> OnDisk {
    let Ok(meta) = std::fs::metadata(path) else { return OnDisk::Missing };
    if !meta.is_file() {
        return OnDisk::Missing;
    }
    if meta.len() > MAX_TEXT {
        return OnDisk::NotText;
    }
    let Ok(bytes) = std::fs::read(path) else { return OnDisk::NotText };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return OnDisk::NotText;
    }
    String::from_utf8(bytes).map_or(OnDisk::NotText, OnDisk::Text)
}

/// The conflicts in a working file's text.
pub fn parse(path: &str, text: &str) -> Result<DiffFile, String> {
    DiffFile::parse_conflicts(path.to_string(), text).map_err(|e| format!("Line {}: {}", e.line(), e.message()))
}

fn state_of(kind: Kind, path: &str, disk: OnDisk) -> State {
    match disk {
        OnDisk::Missing => State::OneSided { kind, here: false },
        _ if !kind.has_markers() => State::OneSided { kind, here: true },
        OnDisk::NotText => State::NotText,
        OnDisk::Text(text) => match parse(path, &text) {
            Ok(file) if file.conflicts().is_empty() => State::Unmarked,
            Ok(_) => State::Marked(text),
            Err(why) => State::Unreadable(why),
        },
    }
}

/// Reads the file at `path` (relative to `root`) as git and the disk have it now.
pub fn read(root: &Path, path: &str) -> Read {
    let Some(status) = git::status_of(root, path) else { return Read { state: State::Resolved, stopped: None } };
    let kind = status.files.iter().find(|f| f.path == path).and_then(Kind::of);
    let state = match kind {
        Some(kind) => state_of(kind, path, on_disk(&root.join(path))),
        None => State::Resolved,
    };
    Read { state, stopped: status.stopped }
}

/// What a button of a conflict tab does to the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Stage the file as it is in the folder.
    Keep,
    /// Delete the file and stage that.
    Delete,
    /// Take one side's whole file and stage it.
    Current,
    Incoming,
    /// Open the file to edit it by hand.
    Open,
}

impl Choice {
    /// The button's label; `marked` when the file's own markers were resolved rather than a side kept.
    pub fn label(self, marked: bool) -> &'static str {
        match self {
            Choice::Keep if marked => "Mark as resolved",
            Choice::Keep => "Keep file",
            Choice::Delete => "Delete file",
            Choice::Current => "Use current file",
            Choice::Incoming => "Use incoming file",
            Choice::Open => "Open file",
        }
    }
}

/// What to say in place of a file's lines when there are none to choose between: a heading, a
/// sentence on what to do, and the buttons that do it.
pub fn advice(state: &State, stopped: Option<&Stopped>) -> Option<(String, String, Vec<Choice>)> {
    let sides = || stopped.map(Stopped::explain).unwrap_or_else(|| "Current is what was here; incoming is what was being brought in.".into());
    Some(match state {
        State::Marked(_) => return None,
        State::Resolved => {
            ("This conflict is resolved.".into(), "The file is staged, or the merge it came from is over. You can close this tab.".into(), vec![])
        }
        State::Unmarked => (
            "No conflict markers are left in this file.".into(),
            "Mark it as resolved to stage it as it is now, or open it to check it first.".into(),
            vec![Choice::Keep, Choice::Open],
        ),
        State::Unreadable(why) => (
            "Tern can't follow the conflict markers in this file.".into(),
            format!("{why}. Open the file to fix it by hand, then mark it as resolved."),
            vec![Choice::Open, Choice::Keep],
        ),
        State::NotText => (
            "This file isn't text Tern can show, so there are no lines to choose between.".into(),
            format!("Use one side's whole file. {}", sides()),
            vec![Choice::Current, Choice::Incoming],
        ),
        State::OneSided { kind, here: false } if kind.has_markers() => (
            "This file is no longer in the folder.".into(),
            "Delete it to resolve the conflict that way, or put it back and stage it.".into(),
            vec![Choice::Delete],
        ),
        State::OneSided { kind: Kind::BothDeleted, .. } => (
            format!("{}.", Kind::BothDeleted.describe(stopped)),
            "A side may have moved it: look for it under another name in the list. Delete it here to resolve this.".into(),
            vec![Choice::Delete],
        ),
        State::OneSided { kind, here } => {
            let what = match kind {
                Kind::OnlyCurrent | Kind::OnlyIncoming => "The other side moved or renamed it differently.",
                _ => "One side's changes would be lost with the file, so git left the choice to you.",
            };
            let (keep, choices) =
                if *here { ("Keep the file, or delete it.", vec![Choice::Keep, Choice::Delete]) } else { ("Delete it to resolve this.", vec![Choice::Delete]) };
            (format!("{}.", kind.describe(stopped)), format!("{what} {keep}"), choices)
        }
    })
}

/// The file's text with each conflict that has a choice replaced by the lines kept. A conflict
/// with none stays as it is, markers and all, so choices can be saved a few at a time.
pub fn apply(text: &str, conflicts: &[DiffConflict], chosen: impl Fn(usize) -> Option<DiffConflictResolution>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    // The conflicts' lines are counted from 1, with the end left out.
    let slice = |r: std::ops::Range<usize>| lines.get(r.start.saturating_sub(1)..r.end.saturating_sub(1)).unwrap_or_default().concat();
    let mut out = String::with_capacity(text.len());
    let mut next = 1;
    for (ix, conflict) in conflicts.iter().enumerate() {
        let Some(keep) = chosen(ix) else { continue };
        let all = conflict.lines();
        out.push_str(&slice(next..all.start));
        match keep {
            DiffConflictResolution::Current => out.push_str(&slice(conflict.current_lines())),
            DiffConflictResolution::Incoming => out.push_str(&slice(conflict.incoming_lines())),
            // Both: the current lines, then the incoming ones.
            _ => {
                out.push_str(&slice(conflict.current_lines()));
                out.push_str(&slice(conflict.incoming_lines()));
            }
        }
        next = all.end;
    }
    out.push_str(&slice(next..lines.len() + 1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::parse_porcelain_v2;

    const TWO: &str = "one\n<<<<<<< HEAD\ntwo OURS\n=======\ntwo THEIRS\n>>>>>>> feature\nthree\n<<<<<<< HEAD\nnine OURS\n=======\nnine THEIRS\nten THEIRS\n>>>>>>> feature\nend\n";

    fn kept(text: &str, choices: &[Option<DiffConflictResolution>]) -> String {
        let file = parse("a.txt", text).unwrap();
        apply(text, file.conflicts(), |ix| choices.get(ix).copied().flatten())
    }

    #[test]
    fn keeps_the_lines_of_each_choice_and_leaves_the_rest_marked() {
        use DiffConflictResolution::{Both, Current, Incoming};
        assert_eq!(kept(TWO, &[None, None]), TWO, "with nothing chosen the file is as it was");
        assert_eq!(kept(TWO, &[Some(Current), Some(Incoming)]), "one\ntwo OURS\nthree\nnine THEIRS\nten THEIRS\nend\n");
        assert_eq!(kept(TWO, &[Some(Both), Some(Current)]), "one\ntwo OURS\ntwo THEIRS\nthree\nnine OURS\nend\n");
        // One chosen: the other keeps its markers, to choose later.
        let half = kept(TWO, &[Some(Incoming), None]);
        assert_eq!(half, "one\ntwo THEIRS\nthree\n<<<<<<< HEAD\nnine OURS\n=======\nnine THEIRS\nten THEIRS\n>>>>>>> feature\nend\n");
        assert_eq!(parse("a.txt", &half).unwrap().conflicts().len(), 1);
        let half = kept(TWO, &[None, Some(Current)]);
        assert_eq!(half, "one\n<<<<<<< HEAD\ntwo OURS\n=======\ntwo THEIRS\n>>>>>>> feature\nthree\nnine OURS\nend\n");
    }

    #[test]
    fn keeps_line_endings_and_drops_the_common_ancestor() {
        use DiffConflictResolution::{Both, Current, Incoming};
        let crlf = "a\r\n<<<<<<< ours\r\nb\r\n=======\r\nc\r\n>>>>>>> theirs\r\nd";
        assert_eq!(kept(crlf, &[Some(Both)]), "a\r\nb\r\nc\r\nd", "Windows line endings, and no newline at the end");
        let diff3 = "<<<<<<< ours\nmine\n||||||| base\nwas\n=======\ntheirs\n>>>>>>> theirs\n";
        assert_eq!(kept(diff3, &[Some(Current)]), "mine\n");
        assert_eq!(kept(diff3, &[Some(Both)]), "mine\ntheirs\n", "the common ancestor is in neither side");
        // A side with no lines: the other side deleted them.
        let empty = "top\n<<<<<<< ours\n=======\nadded\n>>>>>>> theirs\n";
        assert_eq!(kept(empty, &[Some(Current)]), "top\n");
        assert_eq!(kept(empty, &[Some(Incoming)]), "top\nadded\n");
    }

    fn conflict(xy: &str) -> FileStatus {
        let out = format!("u {xy} N... 100644 100644 100644 100644 a b c f.txt\0");
        parse_porcelain_v2(&out, Path::new("/r")).files.remove(0)
    }

    #[test]
    fn tells_the_kinds_of_conflict_apart() {
        let kinds: Vec<Kind> = ["UU", "AA", "DD", "DU", "UD", "AU", "UA"].iter().map(|xy| Kind::of(&conflict(xy)).unwrap()).collect();
        assert_eq!(
            kinds,
            [Kind::BothChanged, Kind::BothAdded, Kind::BothDeleted, Kind::DeletedByCurrent, Kind::DeletedByIncoming, Kind::OnlyCurrent, Kind::OnlyIncoming]
        );
        let changed = parse_porcelain_v2("1 .M N... 100644 100644 100644 a b f.txt\0", Path::new("/r")).files.remove(0);
        assert_eq!(Kind::of(&changed), None, "a file that only changed is not a conflict");

        let merge = Stopped::Merge { into: Some("main".into()), from: "feature".into() };
        assert_eq!(Kind::DeletedByCurrent.describe(Some(&merge)), "Deleted in main, changed in feature");
        assert_eq!(Kind::DeletedByIncoming.describe(None), "Changed in the current side, deleted in the incoming side");
        // In a rebase the sides swap: the branch replayed onto is current, your commit comes in.
        let rebase =
            Stopped::Rebase { branch: Some("topic".into()), onto: "origin/main".into(), commit: Some(("1a2b3c4".into(), "Fix".into())), step: Some((2, 5)) };
        assert_eq!(Kind::DeletedByCurrent.describe(Some(&rebase)), "Deleted in origin/main, changed in your commit 1a2b3c4");
    }

    #[test]
    fn says_what_a_file_with_no_lines_to_choose_needs() {
        let text = |t: &str| OnDisk::Text(t.into());
        assert_eq!(state_of(Kind::BothChanged, "a.txt", text(TWO)), State::Marked(TWO.into()));
        assert_eq!(state_of(Kind::BothChanged, "a.txt", text("one\ntwo\n")), State::Unmarked, "its markers were edited away");
        assert!(matches!(state_of(Kind::BothAdded, "a.txt", text("<<<<<<< a\nx\n")), State::Unreadable(why) if why.starts_with("Line ")));
        assert_eq!(state_of(Kind::BothChanged, "a.png", OnDisk::NotText), State::NotText);
        // A side deleted it: its text is one version, whatever is in it.
        assert_eq!(state_of(Kind::DeletedByCurrent, "a.txt", text(TWO)), State::OneSided { kind: Kind::DeletedByCurrent, here: true });
        assert_eq!(state_of(Kind::BothDeleted, "a.txt", OnDisk::Missing), State::OneSided { kind: Kind::BothDeleted, here: false });

        let merge = Stopped::Merge { into: Some("main".into()), from: "feature".into() };
        assert_eq!(advice(&State::Marked(TWO.into()), None), None, "a file with markers shows its lines");
        let (title, _, choices) = advice(&State::OneSided { kind: Kind::DeletedByIncoming, here: true }, Some(&merge)).unwrap();
        assert_eq!((title.as_str(), choices), ("Changed in main, deleted in feature.", vec![Choice::Keep, Choice::Delete]));
        let (_, _, choices) = advice(&State::OneSided { kind: Kind::BothDeleted, here: false }, None).unwrap();
        assert_eq!(choices, vec![Choice::Delete], "a file that is gone can only be deleted");
        let (_, detail, choices) = advice(&State::NotText, Some(&merge)).unwrap();
        assert!(detail.contains("Current change is main") && detail.contains("Incoming change is feature"), "{detail}");
        assert_eq!(choices, vec![Choice::Current, Choice::Incoming]);
        assert_eq!(advice(&State::Unmarked, None).unwrap().2, vec![Choice::Keep, Choice::Open]);
        assert!(advice(&State::Resolved, None).unwrap().2.is_empty(), "a resolved file needs nothing");
    }
}
