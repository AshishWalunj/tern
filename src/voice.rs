//! Voice (issue #99): reading text aloud and dictation, the same whichever program runs in a terminal.
//!
//! Reading aloud runs macOS's `say`, one line at a time, so the line being read can be shown and reading can
//! stop or pause between any two. It uses the voice and speed chosen in System Settings → Accessibility →
//! Spoken Content, and works offline. Before reading, `clean` takes out what only makes sense on screen.
//!
//! Dictation uses Apple's speech recognition (the Speech framework), on the Mac when the language allows it,
//! with the microphone through AVAudioEngine. Nothing runs, and nothing is held, until it is used.
//!
//! macOS-only: `say`, the Speech framework and AVFoundation (CONTRIBUTING.md, "Windows and Linux").

use std::ffi::{CStr, c_char};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use block2::RcBlock;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};

// ---------- cleaning ----------

/// What reading aloud says for `text`: one piece per line worth saying, with the 0-based line it came from (so
/// the editor can select it while it is read). Box drawing, spinners and other screen marks, Markdown's marks
/// and lines left with no letter or digit are dropped; a fenced code block is said as "Code block, N lines.".
pub fn clean(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence: Option<(usize, usize)> = None;
    for (i, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            match fence.take() {
                Some((start, n)) => out.push((start, format!("Code block, {n} line{}.", if n == 1 { "" } else { "s" }))),
                None => fence = Some((i, 0)),
            }
            continue;
        }
        if let Some((_, n)) = &mut fence {
            *n += 1;
            continue;
        }
        let said = clean_line(line);
        if said.chars().any(char::is_alphanumeric) {
            out.push((i, said));
        }
    }
    // An unclosed fence: its lines are still a code block.
    if let Some((start, n)) = fence {
        out.push((start, format!("Code block, {n} line{}.", if n == 1 { "" } else { "s" })));
    }
    out
}

/// Drawing characters (box drawing, blocks, braille spinners) and the marks command-line tools put before a line.
fn is_screen_mark(c: char) -> bool {
    matches!(c as u32, 0x2500..=0x259F | 0x2800..=0x28FF | 0x23E9..=0x23FF | 0x25A0..=0x25FF) || "✻✶✳✢✽·•⎿❯›»".contains(c)
}

fn clean_line(line: &str) -> String {
    let line: String = line.chars().map(|c| if is_screen_mark(c) { ' ' } else { c }).collect();
    let mut s = line.trim();
    s = s.trim_start_matches('#').trim_start();
    if let Some(rest) = s.strip_prefix("> ") {
        s = rest;
    }
    let mut said = String::new();
    for (prefix, says) in [("- [ ] ", "To do: "), ("- [x] ", "Done: "), ("- [X] ", "Done: ")] {
        if let Some(rest) = s.strip_prefix(prefix) {
            said.push_str(says);
            s = rest;
        }
    }
    if said.is_empty() {
        for bullet in ["- ", "* ", "+ "] {
            if let Some(rest) = s.strip_prefix(bullet) {
                s = rest;
            }
        }
    }
    said.push_str(&unlink(s).replace("**", "").replace("__", "").replace('`', ""));
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `[text](url)` becomes `text`: the address isn't worth hearing.
fn unlink(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|c| open + c) else { break };
        let Some(end) = rest[close..].find(')').map(|e| close + e) else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

// ---------- reading aloud ----------

/// The `say` running now, to stop or pause it: its process id, or 0.
#[derive(Clone, Default)]
pub struct Speaker(Arc<AtomicI32>);

impl Speaker {
    /// Says `text` and returns once it has been said, or stopped. Under tests nothing is said.
    pub fn say(&self, text: &str) {
        if crate::control::testing() {
            return;
        }
        let Ok(mut child) = Command::new("say").arg("--").arg(text).spawn() else { return };
        self.0.store(child.id() as i32, Ordering::SeqCst);
        let _ = child.wait();
        self.0.store(0, Ordering::SeqCst);
    }

    fn signal(&self, sig: i32) {
        let pid = self.0.load(Ordering::SeqCst);
        if pid > 0 {
            // SAFETY: the pid is a `say` this Speaker started and hasn't reaped yet.
            unsafe { libc::kill(pid, sig) };
        }
    }

    pub fn stop(&self) {
        self.signal(libc::SIGCONT);
        self.signal(libc::SIGTERM);
    }

    pub fn pause(&self, paused: bool) {
        self.signal(if paused { libc::SIGSTOP } else { libc::SIGCONT });
    }
}

// ---------- dictation ----------

#[link(name = "Speech", kind = "framework")]
unsafe extern "C" {}
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

/// What dictation hears: the words so far (they change as it hears more), then the last words once it stops.
pub enum Heard {
    Words(String),
    Done(String),
    Failed(String),
}

/// Why dictation can't start yet.
pub enum NotYet {
    /// macOS is asking the person; they press the key again after answering.
    Asking,
    /// Turned off for Tern, or not on this Mac: what to tell them.
    Refused(String),
}

/// A dictation in progress: the microphone is on until `finish`.
pub struct Listening {
    engine: Retained<AnyObject>,
    request: Retained<AnyObject>,
    // Kept alive until dictation ends: the recognizer and its task stop if dropped.
    _recognizer: Retained<AnyObject>,
    _task: Retained<AnyObject>,
}

fn class(name: &CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

fn ns_string(s: &CStr) -> Option<Retained<AnyObject>> {
    // SAFETY: stringWithUTF8String: copies a NUL-terminated UTF-8 string.
    unsafe { msg_send![class(c"NSString")?, stringWithUTF8String: s.as_ptr()] }
}

fn to_string(s: *mut AnyObject) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: `s` is an NSString; UTF8String lives as long as it does, and is copied at once.
    let p: *const c_char = unsafe { msg_send![s, UTF8String] };
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// Whether Tern may use the microphone and speech recognition. The first time, macOS asks (with the reasons in
/// Info.plist) and this says `Asking`.
pub fn ready() -> Result<(), NotYet> {
    let refused = |what: &str| NotYet::Refused(format!("Tern isn't allowed to use {what}. Turn it on in System Settings → Privacy & Security → {what}."));
    let (Some(capture), Some(speech)) = (class(c"AVCaptureDevice"), class(c"SFSpeechRecognizer")) else {
        return Err(NotYet::Refused("Dictation isn't available on this Mac.".into()));
    };
    let Some(audio) = ns_string(c"soun") else { return Err(NotYet::Refused("Dictation isn't available on this Mac.".into())) };
    // 0 not asked yet, 1 restricted, 2 denied, 3 allowed: the same numbers for both.
    let mic: isize = unsafe { msg_send![capture, authorizationStatusForMediaType: &*audio] };
    let words: isize = unsafe { msg_send![speech, authorizationStatus] };
    if mic == 0 {
        let answered = RcBlock::new(|_: Bool| {});
        let _: () = unsafe { msg_send![capture, requestAccessForMediaType: &*audio, completionHandler: &*answered] };
        return Err(NotYet::Asking);
    }
    if words == 0 {
        let answered = RcBlock::new(|_: isize| {});
        let _: () = unsafe { msg_send![speech, requestAuthorization: &*answered] };
        return Err(NotYet::Asking);
    }
    if mic != 3 {
        return Err(refused("Microphone"));
    }
    if words != 3 {
        return Err(refused("Speech Recognition"));
    }
    Ok(())
}

/// Turns the microphone on and starts hearing words, in the language macOS is set to. What it hears comes
/// through the receiver until `finish` (or a failure).
pub fn listen() -> Result<(Listening, UnboundedReceiver<Heard>), String> {
    let unavailable = || "Dictation isn't available on this Mac.".to_string();
    let recognizer: Retained<AnyObject> = unsafe { msg_send![class(c"SFSpeechRecognizer").ok_or_else(unavailable)?, new] };
    let available: bool = unsafe { msg_send![&recognizer, isAvailable] };
    if !available {
        return Err("Speech recognition isn't available right now: check the Mac is online, or that its language can be dictated offline.".into());
    }
    let request: Retained<AnyObject> = unsafe { msg_send![class(c"SFSpeechAudioBufferRecognitionRequest").ok_or_else(unavailable)?, new] };
    let on_device: bool = unsafe { msg_send![&recognizer, supportsOnDeviceRecognition] };
    unsafe {
        let _: () = msg_send![&request, setShouldReportPartialResults: true];
        // Words stay on this Mac when its language can be dictated offline.
        let _: () = msg_send![&request, setRequiresOnDeviceRecognition: on_device];
    }

    let engine: Retained<AnyObject> = unsafe { msg_send![class(c"AVAudioEngine").ok_or_else(unavailable)?, new] };
    let input: Option<Retained<AnyObject>> = unsafe { msg_send![&engine, inputNode] };
    let input = input.ok_or("There is no microphone.")?;
    let format: Option<Retained<AnyObject>> = unsafe { msg_send![&input, outputFormatForBus: 0usize] };
    let format = format.ok_or("There is no microphone.")?;
    let rate: f64 = unsafe { msg_send![&format, sampleRate] };
    if rate <= 0. {
        return Err("There is no microphone.".into());
    }
    // The audio thread hands each buffer to the request, which outlives the tap (`finish` removes the tap first).
    let feed = Retained::as_ptr(&request) as usize;
    let tap = RcBlock::new(move |buffer: *mut AnyObject, _when: *mut AnyObject| {
        let _: () = unsafe { msg_send![feed as *mut AnyObject, appendAudioPCMBuffer: buffer] };
    });
    unsafe {
        let _: () = msg_send![&input, installTapOnBus: 0usize, bufferSize: 1024u32, format: &*format, block: &*tap];
        let _: () = msg_send![&engine, prepare];
    }
    let started: bool = unsafe { msg_send![&engine, startAndReturnError: std::ptr::null_mut::<*mut AnyObject>()] };
    if !started {
        unsafe {
            let _: () = msg_send![&input, removeTapOnBus: 0usize];
        }
        return Err("The microphone couldn't be started.".into());
    }

    let (tx, rx) = unbounded();
    let task = start_task(&recognizer, &request, tx).ok_or_else(unavailable)?;
    Ok((Listening { engine, request, _recognizer: recognizer, _task: task }, rx))
}

fn start_task(recognizer: &AnyObject, request: &AnyObject, tx: UnboundedSender<Heard>) -> Option<Retained<AnyObject>> {
    let handler = RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
        if !result.is_null() {
            let best: *mut AnyObject = unsafe { msg_send![result, bestTranscription] };
            let words = if best.is_null() { String::new() } else { to_string(unsafe { msg_send![best, formattedString] }) };
            let last: bool = unsafe { msg_send![result, isFinal] };
            let _ = tx.unbounded_send(if last { Heard::Done(words) } else { Heard::Words(words) });
        } else if !error.is_null() {
            let said: *mut AnyObject = unsafe { msg_send![error, localizedDescription] };
            let _ = tx.unbounded_send(Heard::Failed(to_string(said)));
        }
    });
    unsafe { msg_send![recognizer, recognitionTaskWithRequest: request, resultHandler: &*handler] }
}

impl Listening {
    /// Turns the microphone off; the last words then come through the receiver as `Done`.
    pub fn finish(&self) {
        unsafe {
            let _: () = msg_send![&self.engine, stop];
            let input: Option<Retained<AnyObject>> = msg_send![&self.engine, inputNode];
            if let Some(input) = input {
                let _: () = msg_send![&input, removeTapOnBus: 0usize];
            }
            let _: () = msg_send![&self.request, endAudio];
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::clean;

    fn said(text: &str) -> Vec<String> {
        clean(text).into_iter().map(|(_, s)| s).collect()
    }

    #[test]
    fn leaves_out_what_only_makes_sense_on_screen() {
        let screen = "╭────────────╮\n│ > fix it   │\n╰────────────╯\n✻ Thinking… (4s)\n⏺ I found **the bug** in `auth.ts`.\n  ⏵⏵ auto mode on\n──────\n";
        assert_eq!(said(screen), ["fix it", "Thinking… (4s)", "I found the bug in auth.ts.", "auto mode on"]);
    }

    #[test]
    fn reads_markdown_as_words() {
        let doc = "# Plan\n\n- [ ] Move the token\n- [x] Write the test\n* See [the docs](https://example.com) first\n> Cookies need care";
        assert_eq!(said(doc), ["Plan", "To do: Move the token", "Done: Write the test", "See the docs first", "Cookies need care"]);
    }

    #[test]
    fn says_a_code_block_is_there_and_keeps_line_numbers() {
        let doc = "Run this:\n```bash\nnpm test\nnpm run lint\n```\nThen commit.";
        assert_eq!(clean(doc), [(0, "Run this:".into()), (1, "Code block, 2 lines.".into()), (5, "Then commit.".into())]);
        assert_eq!(said("```\nonly\n"), ["Code block, 1 line."]);
    }
}
