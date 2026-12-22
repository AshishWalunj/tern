//! What keys and mouse buttons do. Every command Tern has is listed here once, with the keys it has by default; the
//! command palette and the Settings page read this list. What is chosen on that page is kept under `bindings` in
//! settings.json, for changed commands only.
//!
//! Keys go into GPUI's keymap. A mouse button is looked up as it goes down, by the `layer` over the part of the
//! window it is in, so nothing runs while the mouse only moves.

use std::collections::BTreeMap;
use std::fmt;

use gpui_kit::component::input::{Copy, Paste, SelectAll};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::actions::*;
use crate::settings::Settings;

/// Commands' bindings as settings.json has them: by the command's id, such as `"nextProject": ["mouse5"]`.
pub type Chosen = BTreeMap<String, Vec<String>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    General,
    Projects,
    Terminal,
    Editor,
    Git,
}

impl Category {
    pub const ALL: [Category; 5] = [Category::General, Category::Projects, Category::Terminal, Category::Editor, Category::Git];

    pub fn title(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Projects => "Projects",
            Category::Terminal => "Terminal",
            Category::Editor => "Editor",
            Category::Git => "Git",
        }
    }
}

/// Where a binding works: for a key, where the keyboard is; for a mouse button, what it is pressed over. One for a
/// part of the window goes before one for anywhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Anywhere,
    Terminal,
    TerminalTabs,
    Editor,
    EditorTabs,
    Projects,
}

impl Scope {
    /// Where a mouse button can be set to work.
    pub const ALL: [Scope; 6] = [Scope::Anywhere, Scope::Terminal, Scope::TerminalTabs, Scope::Editor, Scope::EditorTabs, Scope::Projects];
    /// Where a key can: the keyboard is never in a tab bar or the list of projects.
    pub const KEYS: [Scope; 3] = [Scope::Anywhere, Scope::Terminal, Scope::Editor];

    pub fn title(self) -> &'static str {
        match self {
            Scope::Anywhere => "Anywhere",
            Scope::Terminal => "Terminal",
            Scope::TerminalTabs => "Terminal tabs",
            Scope::Editor => "Editor",
            Scope::EditorTabs => "Editor tabs",
            Scope::Projects => "Project list",
        }
    }

    /// Its name in settings.json, after "in".
    fn key(self) -> &'static str {
        match self {
            Scope::Anywhere => "anywhere",
            Scope::Terminal => "terminal",
            Scope::TerminalTabs => "terminalTabs",
            Scope::Editor => "editor",
            Scope::EditorTabs => "editorTabs",
            Scope::Projects => "projectList",
        }
    }

    /// The key context a key bound here needs. In the editor the text has a context of its own inside the editor's,
    /// and the deepest context wins, so it is named too.
    fn context(self) -> Option<&'static str> {
        match self {
            Scope::Terminal => Some("Terminal"),
            Scope::Editor => Some("(Editor > Input) || (Editor > TextView) || Editor"),
            _ => None,
        }
    }

    fn overlaps(self, other: Scope) -> bool {
        self == other || self == Scope::Anywhere || other == Scope::Anywhere
    }
}

/// A key or a mouse button, with the modifier keys held.
#[derive(Clone, PartialEq, Debug)]
pub enum Input {
    Key { mods: Modifiers, key: String },
    Mouse { mods: Modifiers, button: MouseButton },
}

/// Keys with a name of more than one letter, F1 and the like apart.
const NAMED_KEYS: [&str; 15] =
    ["space", "tab", "enter", "backspace", "escape", "up", "down", "left", "right", "pageup", "pagedown", "home", "end", "delete", "insert"];

/// Mouse buttons as settings.json names them. GPUI passes on these five and no others.
const BUTTONS: [(&str, &str, MouseButton); 5] = [
    ("click", "Click", MouseButton::Left),
    ("right-click", "Right click", MouseButton::Right),
    ("middle-click", "Middle click", MouseButton::Middle),
    ("mouse4", "Mouse 4", MouseButton::Navigate(NavigationDirection::Back)),
    ("mouse5", "Mouse 5", MouseButton::Navigate(NavigationDirection::Forward)),
];

/// What Shift makes of a key on a US keyboard, the unshifted key second. macOS reports ⇧⌘] as ⌘}.
const SHIFTED: [(&str, &str); 21] = [
    ("~", "`"),
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("_", "-"),
    ("+", "="),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
];

/// Shortcuts macOS takes for itself, as it is set up at first.
const SYSTEM_KEYS: [(&str, &str); 14] = [
    ("cmd-space", "Spotlight"),
    ("cmd-tab", "switching apps"),
    ("shift-cmd-tab", "switching apps"),
    ("cmd-`", "switching windows"),
    ("shift-cmd-3", "screenshots"),
    ("shift-cmd-4", "screenshots"),
    ("shift-cmd-5", "screenshots"),
    ("ctrl-up", "Mission Control"),
    ("ctrl-down", "Mission Control"),
    ("ctrl-left", "switching spaces"),
    ("ctrl-right", "switching spaces"),
    ("alt-cmd-escape", "Force Quit"),
    ("ctrl-cmd-q", "locking the screen"),
    ("ctrl-cmd-space", "emoji and symbols"),
];

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=35).contains(&n))
}

/// Whether a key can be in a shortcut. Modifiers let go on their own are reported as keys too, and cannot.
pub fn is_key(key: &str) -> bool {
    key.chars().count() == 1 || NAMED_KEYS.contains(&key) || is_function_key(key)
}

impl Input {
    /// "shift-cmd-p", "f5", "middle-click", "cmd-mouse5".
    fn parse(text: &str) -> Option<Input> {
        let mut mods = Modifiers::none();
        let mut rest = text;
        let name = loop {
            let Some((word, after)) = rest.split_once('-').filter(|(_, after)| !after.is_empty()) else { break rest };
            match word {
                "ctrl" => mods.control = true,
                "alt" => mods.alt = true,
                "shift" => mods.shift = true,
                "cmd" => mods.platform = true,
                "fn" => mods.function = true,
                _ => break rest,
            }
            rest = after;
        };
        if let Some((_, _, button)) = BUTTONS.iter().find(|(id, _, _)| *id == name) {
            return Some(Input::Mouse { mods, button: *button });
        }
        is_key(name).then(|| {
            mods.shift |= name.chars().all(char::is_uppercase);
            Input::Key { mods, key: name.to_lowercase() }
        })
    }

    pub fn mods(&self) -> &Modifiers {
        match self {
            Input::Key { mods, .. } | Input::Mouse { mods, .. } => mods,
        }
    }

    pub fn is_mouse(&self) -> bool {
        matches!(self, Input::Mouse { .. })
    }

    /// As it is shown: "⇧⌘P", "⌘ Middle click", "Mouse 5".
    pub fn label(&self) -> String {
        match self {
            Input::Key { mods, key } => Kbd::format(&Keystroke { modifiers: *mods, key: key.clone(), key_char: None }),
            Input::Mouse { mods, button } => {
                let name = BUTTONS.iter().find(|(_, _, b)| b == button).map(|(_, name, _)| *name).unwrap_or("Mouse");
                let held = Kbd::format(&Keystroke { modifiers: *mods, key: String::new(), key_char: None });
                if held.is_empty() { name.to_string() } else { format!("{held} {name}") }
            }
        }
    }

    /// With a key Shift changes written as Shift and the key it is on, so "⌘}" and "⇧⌘]" compare equal.
    fn unshifted(&self) -> Input {
        let mut same = self.clone();
        if let Input::Key { mods, key } = &mut same
            && let Some((_, plain)) = SHIFTED.iter().find(|(shifted, _)| shifted == key)
        {
            mods.shift = true;
            *key = plain.to_string();
        }
        same
    }

    fn same(&self, other: &Input) -> bool {
        self.unshifted() == other.unshifted()
    }

    /// Why this can't be bound, if it can't: Tern could not be used, or put right again, with it.
    pub fn refusal(&self) -> Option<&'static str> {
        let m = self.mods();
        match self {
            Input::Key { key, .. } if !(m.control || m.alt || m.platform) && !is_function_key(key) => {
                Some("This key is needed for typing. Hold ⌘, ⌃ or ⌥ with it.")
            }
            Input::Mouse { button: MouseButton::Left, .. } if !(m.control || m.alt || m.platform || m.shift) => {
                Some("A plain click is how everything in Tern is used. Hold ⌘, ⌃, ⌥ or ⇧ with it.")
            }
            _ => None,
        }
    }
}

impl fmt::Display for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.mods();
        for (held, name) in [(m.function, "fn-"), (m.control, "ctrl-"), (m.alt, "alt-"), (m.shift, "shift-"), (m.platform, "cmd-")] {
            if held {
                f.write_str(name)?;
            }
        }
        match self {
            Input::Key { key, .. } => f.write_str(key),
            Input::Mouse { button, .. } => f.write_str(BUTTONS.iter().find(|(_, _, b)| b == button).map(|(id, _, _)| *id).unwrap_or("click")),
        }
    }
}

/// One thing that runs a command, and where it does. In settings.json: "cmd-p", "middle-click in editorTabs".
#[derive(Clone, PartialEq, Debug)]
pub struct Binding {
    pub input: Input,
    pub scope: Scope,
}

impl Binding {
    pub fn parse(text: &str) -> Option<Binding> {
        let (input, scope) = match text.split_once(" in ") {
            Some((input, scope)) => (input, Scope::ALL.into_iter().find(|s| s.key() == scope.trim())?),
            None => (text, Scope::Anywhere),
        };
        let input = Input::parse(input.trim())?;
        (input.is_mouse() || Scope::KEYS.contains(&scope)).then_some(Binding { input, scope })
    }

    fn same(&self, other: &Binding) -> bool {
        self.scope == other.scope && self.input.same(&other.input)
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.input)?;
        if self.scope == Scope::Anywhere { Ok(()) } else { write!(f, " in {}", self.scope.key()) }
    }
}

/// Something Tern can do.
pub struct Command {
    /// Its name in settings.json.
    pub id: String,
    pub label: String,
    pub category: Category,
    /// Other words it is found by.
    pub keywords: &'static [&'static str],
    /// Its icon in the command palette; None keeps it out of there.
    pub icon: Option<&'static str>,
    pub action: Box<dyn Action>,
    pub defaults: Vec<Binding>,
}

impl Command {
    fn listed(mut self, icon: &'static str, keywords: &'static [&'static str]) -> Self {
        self.icon = Some(icon);
        self.keywords = keywords;
        self
    }
}

/// The command a tab bar treats apart: over a tab, it closes that tab.
const CLOSE_TAB: &str = "closeTab";

/// Every command, the palette's in the order it lists them. A command added here can be given a key or a mouse
/// button on the Settings page, and shows what it has in the palette.
pub fn commands() -> Vec<Command> {
    use Category::*;
    let cmd = |id: &str, label: &str, category: Category, defaults: &[&str], action: Box<dyn Action>| Command {
        id: id.into(),
        label: label.into(),
        category,
        keywords: &[],
        icon: None,
        action,
        defaults: defaults.iter().filter_map(|d| Binding::parse(d)).collect(),
    };
    let theme = |id: &str, label: &str, theme: &str| cmd(id, label, General, &[], Box::new(SetTheme { theme: theme.into() }));
    let place = |id: &str, label: &str, at: &str| cmd(id, label, Projects, &[], Box::new(SetProjectList { at: at.into() }));
    let detail = |id: &str, label: &str, detail: &str| cmd(id, label, Projects, &[], Box::new(ToggleListDetail { detail: detail.into() }));
    let mut list = vec![
        cmd("formatDocument", "Format document", Editor, &[], Box::new(FormatDocument))
            .listed("icons/wand-sparkles.svg", &["beautify", "prettier", "rustfmt", "tidy"]),
        // In the editor only: a program in a terminal keeps F12 for itself.
        cmd("goToDefinition", "Go to definition", Editor, &["f12 in editor"], Box::new(GoToDefinition))
            .listed("icons/corner-down-right.svg", &["jump", "declaration", "symbol", "function", "import", "source"]),
        // Voice (src/voice.rs): the same in a terminal, whatever runs there, and in the editor.
        cmd("readAloud", "Read aloud", General, &["alt-cmd-r"], Box::new(ReadAloud))
            .listed("icons/volume-2.svg", &["speak", "say", "voice", "listen", "selection", "file", "tts", "stop reading"]),
        cmd("readLastResponse", "Read last response aloud", General, &[], Box::new(ReadLastResponse))
            .listed("icons/volume-2.svg", &["speak", "say", "voice", "answer", "output", "claude", "codex", "gemini", "agent"]),
        cmd("pauseReading", "Pause or resume reading", General, &[], Box::new(PauseReading)).listed("icons/pause.svg", &["speak", "voice", "resume"]),
        cmd("dictate", "Dictate", General, &["alt-cmd-v"], Box::new(Dictate))
            .listed("icons/mic.svg", &["voice", "speech", "talk", "microphone", "type", "transcribe", "speak"]),
        cmd("quickOpen", "Go to file or terminal…", General, &["cmd-p"], Box::new(QuickOpen)).listed("icons/search.svg", &["open", "find", "quick", "search"]),
        cmd("newTerminal", "New terminal", Terminal, &["cmd-t"], Box::new(NewTerminal)).listed("icons/terminal.svg", &["tab", "shell"]),
        cmd("newTerminalInFolder", "New terminal in folder…", Terminal, &["shift-cmd-t"], Box::new(NewTerminalInFolder))
            .listed("icons/terminal.svg", &["tab", "shell"]),
        cmd("newProject", "New project…", Projects, &["cmd-n"], Box::new(NewProject)).listed("icons/folder-plus.svg", &["folder", "add"]),
        cmd("newTextFile", "New text file", Editor, &["alt-cmd-n"], Box::new(NewTextFile)).listed("icons/file-plus.svg", &["untitled", "paste"]),
        cmd("saveFile", "Save file", Editor, &["cmd-s"], Box::new(SaveFile)).listed("icons/file.svg", &["write"]),
        cmd(CLOSE_TAB, "Close tab", General, &["cmd-w"], Box::new(CloseTab)).listed("icons/close.svg", &[]),
        cmd("toggleSidebar", "Sidebar", General, &["ctrl-cmd-s"], Box::new(ToggleSidebar))
            .listed("icons/panel-left.svg", &["projects", "terminals", "list", "collapse", "expand", "show", "hide"]),
        cmd("toggleFiles", "Files", General, &["cmd-b"], Box::new(ToggleFiles)).listed("icons/folder.svg", &["explorer", "tree", "browser", "show", "hide"]),
        cmd("toggleGit", "Git status", Git, &["shift-cmd-g"], Box::new(ToggleGit))
            .listed("icons/git-branch.svg", &["changes", "commit", "diff", "show", "hide"]),
        cmd("toggleRemote", "Remote Access", General, &[], Box::new(ToggleRemote))
            .listed("icons/screen-share.svg", &["phone", "tether", "share", "link", "qr"]),
        cmd("focusTerminal", "Focus terminal", Terminal, &["cmd-j"], Box::new(FocusTerminal)).listed("icons/terminal.svg", &[]),
        cmd("clearTerminal", "Clear terminal", Terminal, &["cmd-k in terminal"], Box::new(ClearTerminal)).listed("icons/terminal.svg", &["reset"]),
        cmd("nextTerminal", "Next terminal", Terminal, &["shift-cmd-]"], Box::new(NextTerminal)).listed("icons/terminal.svg", &["tab", "switch"]),
        cmd("previousTerminal", "Previous terminal", Terminal, &["shift-cmd-["], Box::new(PrevTerminal)).listed("icons/terminal.svg", &["tab", "switch"]),
        cmd("nextProject", "Next project", Projects, &[], Box::new(NextProject)).listed("icons/folder.svg", &["switch"]),
        cmd("previousProject", "Previous project", Projects, &[], Box::new(PrevProject)).listed("icons/folder.svg", &["switch"]),
        cmd("biggerText", "Bigger text", General, &["cmd-=", "cmd-+"], Box::new(FontBigger)).listed("icons/a-large-small.svg", &["font", "zoom", "size"]),
        cmd("smallerText", "Smaller text", General, &["cmd--"], Box::new(FontSmaller)).listed("icons/a-large-small.svg", &["font", "zoom", "size"]),
        cmd("defaultTextSize", "Default text size", General, &["cmd-0"], Box::new(FontReset)).listed("icons/a-large-small.svg", &["font", "zoom", "reset"]),
        cmd("settings", "Settings", General, &["cmd-,"], Box::new(OpenSettings)).listed("icons/settings.svg", &["preferences", "theme", "font"]),
        cmd("newWindow", "New window", General, &["shift-cmd-n"], Box::new(NewWindow)).listed("icons/panel-left.svg", &[]),
        cmd("openFolder", "Open folder…", General, &["cmd-o"], Box::new(OpenFolder)).listed("icons/folder-open.svg", &["workspace"]),
        cmd("checkForUpdates", "Check for updates", General, &[], Box::new(CheckForUpdates)).listed("icons/download.svg", &["version", "upgrade"]),
        // In the menus or a shortcut only.
        cmd("commandPalette", "Command palette…", General, &["shift-cmd-p"], Box::new(CommandPalette)),
        cmd("closeWindow", "Close window", General, &["shift-cmd-w"], Box::new(CloseWindow)),
        cmd("renameWorkspace", "Rename workspace…", General, &[], Box::new(RenameWorkspace)),
        cmd("minimize", "Minimize", General, &["cmd-m"], Box::new(Minimize)),
        cmd("zoom", "Zoom window", General, &[], Box::new(Zoom)),
        cmd("hide", "Hide Tern", General, &["cmd-h"], Box::new(Hide)),
        cmd("hideOthers", "Hide others", General, &["alt-cmd-h"], Box::new(HideOthers)),
        cmd("showAll", "Show all", General, &[], Box::new(ShowAll)),
        cmd("quit", "Quit Tern", General, &["cmd-q"], Box::new(Quit)),
        theme("darkTheme", "Dark theme", "dark"),
        theme("lightTheme", "Light theme", "light"),
        theme("systemTheme", "Match the system's theme", "system"),
        place("projectsOnTheLeft", "Show projects on the left", "left"),
        place("projectsOnTop", "Show projects on top", "top"),
        detail("showFolder", "Each project shows its folder", "folder"),
        detail("showBranch", "Each project shows its branch", "branch"),
        detail("showProgram", "Each project shows its running program", "program"),
        cmd("toggleRendered", "Markdown preview", Editor, &[], Box::new(ToggleRendered)),
        // On a terminal these act on it rather than on a text field.
        cmd("copy", "Copy", Terminal, &["cmd-c in terminal"], Box::new(Copy)),
        cmd("paste", "Paste", Terminal, &["cmd-v in terminal"], Box::new(Paste)),
        cmd("selectAll", "Select all", Terminal, &["cmd-a in terminal"], Box::new(SelectAll)),
    ];
    // Projects in the order of their list, and the shown project's tabs.
    for n in 1..=9 {
        let (id, label) = (format!("project{n}"), format!("Go to project {n}"));
        list.push(cmd(&id, &label, Projects, &[&format!("cmd-{n}")], Box::new(SelectProject { index: n - 1 })));
    }
    for n in 1..=9 {
        let (id, label) = (format!("tab{n}"), format!("Go to tab {n}"));
        list.push(cmd(&id, &label, Terminal, &[&format!("alt-cmd-{n}")], Box::new(SelectTerminal { index: n - 1 })));
    }
    list
}

/// A command's bindings with `chosen` in settings.json.
pub fn of(command: &Command, chosen: &Chosen) -> Vec<Binding> {
    match chosen.get(&command.id) {
        Some(list) => list.iter().filter_map(|b| Binding::parse(b)).filter(|b| b.input.refusal().is_none()).collect(),
        None => command.defaults.clone(),
    }
}

/// Give a command these bindings. Its defaults are not written down, so a later Tern can change them.
fn set(command: &Command, list: &[Binding], chosen: &mut Chosen) {
    if list == command.defaults.as_slice() {
        chosen.remove(&command.id);
    } else {
        chosen.insert(command.id.clone(), list.iter().map(Binding::to_string).collect());
    }
}

/// The other commands that `binding` would run, in the same place (which it can't share) or in one that overlaps
/// (where the one for a part of the window goes first).
pub fn clashes<'a>(commands: &'a [Command], chosen: &Chosen, id: &str, binding: &Binding) -> Vec<(&'a Command, Binding)> {
    let others = commands.iter().filter(|c| c.id != id);
    others
        .flat_map(|c| of(c, chosen).into_iter().map(move |b| (c, b)))
        .filter(|(_, b)| b.scope.overlaps(binding.scope) && b.input.same(&binding.input))
        .collect()
}

/// Take what `list` uses away from every other command.
fn take(commands: &[Command], chosen: &mut Chosen, id: &str, list: &[Binding]) {
    for other in commands.iter().filter(|c| c.id != id) {
        let has = of(other, chosen);
        let left: Vec<Binding> = has.iter().filter(|b| !list.iter().any(|t| t.same(b))).cloned().collect();
        if left.len() < has.len() {
            set(other, &left, chosen);
        }
    }
}

/// Add a binding to a command, in place of `was` if given, and take it away from a command that has it.
pub fn bind(commands: &[Command], chosen: &mut Chosen, id: &str, was: Option<&Binding>, new: Binding) {
    let Some(command) = commands.iter().find(|c| c.id == id) else { return };
    take(commands, chosen, id, std::slice::from_ref(&new));
    let mut list = of(command, chosen);
    let at = was.and_then(|w| list.iter().position(|b| b == w));
    match at.and_then(|i| list.get_mut(i)) {
        Some(b) => *b = new.clone(),
        None => list.push(new.clone()),
    }
    // Set to what the command had already: once is enough.
    let mut seen = false;
    list.retain(|b| !b.same(&new) || !std::mem::replace(&mut seen, true));
    set(command, &list, chosen);
}

pub fn unbind(commands: &[Command], chosen: &mut Chosen, id: &str, binding: &Binding) {
    let Some(command) = commands.iter().find(|c| c.id == id) else { return };
    let left: Vec<Binding> = of(command, chosen).into_iter().filter(|b| b != binding).collect();
    set(command, &left, chosen);
}

/// Back to a command's defaults, taking them from a command that was given one since.
pub fn reset(commands: &[Command], chosen: &mut Chosen, id: &str) {
    let Some(command) = commands.iter().find(|c| c.id == id) else { return };
    take(commands, chosen, id, &command.defaults);
    chosen.remove(id);
}

/// What is wrong with `bindings` in settings.json. The rest of it still applies.
pub fn problems(chosen: &Chosen) -> Vec<String> {
    if chosen.is_empty() {
        return vec![];
    }
    let commands = commands();
    let mut out = vec![];
    for (id, list) in chosen {
        let Some(command) = commands.iter().find(|c| c.id == *id) else {
            out.push(format!("bindings: unknown action \"{id}\"."));
            continue;
        };
        for text in list {
            match Binding::parse(text) {
                None => out.push(format!("bindings.{id}: \"{text}\" is not a binding like \"cmd-p\", \"mouse5\" or \"middle-click in editorTabs\".")),
                Some(b) => match b.input.refusal() {
                    Some(why) => out.push(format!("bindings.{id}: \"{text}\" can't be used. {why}")),
                    None => {
                        let taken = clashes(&commands, chosen, id, &b)
                            .into_iter()
                            .find(|(other, o)| o.scope == b.scope && (!chosen.contains_key(&other.id) || other.id > *id));
                        if let Some((other, _)) = taken {
                            out.push(format!("bindings: {} is set for both \"{}\" and \"{}\".", b.input.label(), command.label, other.label));
                        }
                    }
                },
            }
        }
    }
    out
}

/// The bindings in use.
pub struct Bindings {
    pub commands: Vec<Command>,
    /// The UI kit's own keys (moving and editing in text fields, lists and menus), which go back in with ours.
    kit: Vec<KeyBinding>,
    chosen: Chosen,
}

impl Global for Bindings {}

/// Put the keys in the keymap. Once, after the UI kit has added its own and settings.json is read.
pub fn init(cx: &mut App) {
    let kit = cx.key_bindings().borrow().bindings().cloned().collect();
    let chosen = cx.global::<Settings>().file.bindings.clone();
    cx.set_global(Bindings { commands: commands(), kit, chosen });
    fill_keymap(cx);
}

/// Follow settings.json, when its bindings are no longer the ones in use.
pub fn apply(cx: &mut App) {
    let Some(b) = cx.try_global::<Bindings>() else { return };
    let chosen = &cx.global::<Settings>().file.bindings;
    if b.chosen != *chosen {
        let chosen = chosen.clone();
        cx.global_mut::<Bindings>().chosen = chosen;
        fill_keymap(cx);
    }
}

fn fill_keymap(cx: &mut App) {
    let b = cx.global::<Bindings>();
    let mut keys = b.kit.clone();
    keys.extend([
        KeyBinding::new("escape", CloseSettings, Some("Settings")),
        // The UI kit's root moves focus on Tab; in a terminal, Tab belongs to the shell (completion).
        KeyBinding::new("tab", NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
    ]);
    // Of two for the same key, the later one wins: so one for a part of the window comes after one for anywhere,
    // and one someone chose after a default.
    let mut ours: Vec<(Scope, bool, &Command, Binding)> =
        b.commands.iter().flat_map(|c| of(c, &b.chosen).into_iter().map(move |k| (k.scope, b.chosen.contains_key(&c.id), c, k))).collect();
    ours.sort_by_key(|(scope, chosen, ..)| (*scope != Scope::Anywhere, *chosen));
    for (scope, chosen, command, binding) in ours {
        let Input::Key { mods, key } = &binding.input else { continue };
        let context = scope.context().and_then(|s| KeyBindingContextPredicate::parse(s).ok()).map(std::rc::Rc::new);
        // "shift-cmd-]" written in the file by hand is ⌘} when it is pressed. (A default like it is in the menu bar,
        // which macOS matches by itself, and is shown as it is written.)
        let pressed = SHIFTED
            .iter()
            .find(|(_, plain)| chosen && mods.shift && plain == key)
            .map(|(shifted, _)| Input::Key { mods: Modifiers { shift: false, ..*mods }, key: shifted.to_string() });
        // A key chosen for one part of the window is kept out of the menu bar, which would run it in the others.
        let only_there = chosen && scope != Scope::Anywhere;
        let action = || if only_there { Box::new(RunCommand { id: command.id.clone() }) } else { command.action.boxed_clone() };
        for input in pressed.iter().chain([&binding.input]) {
            keys.extend(KeyBinding::load(&input.to_string(), action(), context.clone(), false, None, cx));
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(keys);
}

/// Run a command where the keyboard is.
pub fn run(id: &str, window: &mut Window, cx: &mut App) {
    if let Some(action) = cx.global::<Bindings>().commands.iter().find(|c| c.id == id).map(|c| c.action.boxed_clone()) {
        window.dispatch_action(action, cx);
    }
}

/// The key that runs a command, as it is shown, or else the mouse button that does.
pub fn shortcut(id: &str, cx: &App) -> Option<String> {
    let b = cx.global::<Bindings>();
    let list = of(b.commands.iter().find(|c| c.id == id)?, &b.chosen);
    list.iter().find(|b| !b.input.is_mouse()).or(list.first()).map(|b| b.input.label())
}

/// A tooltip with what runs the command: "Files (⌘B)".
pub fn tip(text: impl fmt::Display, id: &str, cx: &App) -> String {
    match shortcut(id, cx) {
        Some(keys) => format!("{text} ({keys})"),
        None => text.to_string(),
    }
}

/// What a text field does with `input` now, which it would no longer do: "Undo".
pub fn text_editing_use(binding: &Binding, cx: &App) -> Option<String> {
    let Input::Key { mods, key } = &binding.input else { return None };
    if binding.scope == Scope::Terminal {
        return None;
    }
    let pressed = [Keystroke { modifiers: *mods, key: key.clone(), key_char: None }];
    let name =
        cx.global::<Bindings>().kit.iter().find(|k| k.match_keystrokes(&pressed) == Some(false) && k.action().name().starts_with("input::"))?.action().name();
    // "input::SelectAll" is "Select all".
    let mut words = String::new();
    for ch in name.rsplit("::").next()?.chars() {
        if ch.is_uppercase() && !words.is_empty() {
            words.push(' ');
            words.extend(ch.to_lowercase());
        } else {
            words.push(ch);
        }
    }
    Some(words)
}

/// What else to know before binding this: it takes something away, or may never reach Tern.
pub fn warnings(binding: &Binding, cx: &App) -> Vec<String> {
    let (input, m) = (&binding.input, binding.input.mods());
    let mut out = vec![];
    if let Some((_, what)) = SYSTEM_KEYS.iter().find(|(k, _)| Input::parse(k).is_some_and(|k| k.same(input))) {
        out.push(format!("macOS uses {} for {what}, so it may not reach Tern.", input.label()));
    }
    if let Some(what) = text_editing_use(binding, cx) {
        out.push(format!("While you edit text, {} is \"{what}\". This takes its place.", input.label()));
    }
    let in_terminal = Scope::Terminal.overlaps(binding.scope);
    if matches!(input, Input::Mouse { button: MouseButton::Left, .. }) && Scope::Editor.overlaps(binding.scope) && *m == Modifiers::command() {
        out.push("In the editor, ⌘ click goes to a definition. This takes its place.".into());
    }
    match input {
        Input::Key { .. } if in_terminal && m.control && !m.platform => {
            out.push(format!("Programs in a terminal no longer get {}.", input.label()));
        }
        Input::Key { key, .. } if m.alt && !m.control && !m.platform && key.chars().count() == 1 => {
            out.push(format!("{} types a character on many keyboards. It no longer will.", input.label()));
        }
        Input::Mouse { button: MouseButton::Left, .. } if in_terminal && m.platform => {
            out.push("In a terminal, ⌘ click opens links and files. This takes its place.".into());
        }
        Input::Mouse { button: MouseButton::Left, .. } if m.shift && !(m.control || m.alt || m.platform) => {
            out.push("⇧ click extends a selection. This takes its place.".into());
        }
        Input::Mouse { button: MouseButton::Right, .. } if !(m.control || m.alt || m.platform || m.shift) => {
            out.push("A right click opens menus. This takes its place.".into());
        }
        _ => {}
    }
    out
}

/// The command a mouse button runs when it goes down over a part of the window.
fn pressed<'a>(e: &MouseDownEvent, scope: Scope, cx: &'a App) -> Option<&'a Command> {
    let b = cx.try_global::<Bindings>()?;
    // No command has a mouse button until someone gives it one.
    let of_scope = |wanted: Scope| {
        b.commands.iter().filter(|c| b.chosen.contains_key(&c.id)).find(|c| {
            of(c, &b.chosen)
                .iter()
                .any(|k| k.scope == wanted && matches!(&k.input, Input::Mouse { mods, button } if *button == e.button && *mods == e.modifiers))
        })
    };
    of_scope(scope).or_else(|| of_scope(Scope::Anywhere))
}

/// Whether a press over a tab closes tabs: then it closes that one, whichever is shown.
pub fn closes_tab(e: &MouseDownEvent, scope: Scope, cx: &App) -> bool {
    pressed(e, scope, cx).is_some_and(|c| c.id == CLOSE_TAB)
}

/// Goes last in a part of the window: runs the command a mouse button has there, before what is under it hears of
/// the press. `focus` puts the keyboard in that part, as a click does, for commands that act where it is. The whole
/// window has one for `Scope::Anywhere` after its parts, so theirs go first.
pub fn layer(scope: Scope, focus: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    div().absolute().inset_0().capture_any_mouse_down(move |e, window, cx| {
        let Some(action) = pressed(e, scope, cx).map(|c| c.action.boxed_clone()) else { return };
        cx.stop_propagation();
        window.prevent_default();
        focus(window, cx);
        window.dispatch_action(action, cx);
    })
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use gpui_kit::{KeyBindingContextPredicate, KeyContext};

    use super::{Binding, Chosen, Command, Input, Scope, bind, clashes, commands, of, problems, reset, unbind};

    fn b(text: &str) -> Binding {
        Binding::parse(text).unwrap_or_else(|| panic!("{text} should parse"))
    }

    fn shown(commands: &[Command], chosen: &Chosen, id: &str) -> Vec<String> {
        of(commands.iter().find(|c| c.id == id).unwrap(), chosen).iter().map(Binding::to_string).collect()
    }

    #[test]
    fn every_default_is_valid_and_unique() {
        let commands = commands();
        // `commands` leaves out a default that doesn't parse, so the ones with a shortcut are counted.
        assert_eq!(commands.iter().map(|c| c.defaults.len()).sum::<usize>(), 51);
        for (i, c) in commands.iter().enumerate() {
            assert!(commands[..i].iter().all(|o| o.id != c.id), "{} twice", c.id);
            for d in &c.defaults {
                assert!(d.input.refusal().is_none(), "{}: {d}", c.id);
                assert!(clashes(&commands, &Chosen::new(), &c.id, d).is_empty(), "{}: {d} is another's too", c.id);
            }
        }
    }

    #[test]
    fn bindings_read_back_as_written() {
        for text in [
            "cmd-p",
            "shift-cmd-p",
            "ctrl-alt-shift-cmd-f5",
            "cmd--",
            "f12",
            "cmd-k in terminal",
            "mouse5",
            "shift-middle-click in terminalTabs",
            "cmd-click",
            "right-click in terminal",
        ] {
            assert_eq!(b(text).to_string(), text);
        }
        assert_eq!(b("cmd-shift-p").to_string(), "shift-cmd-p", "modifiers in any order");
        assert_eq!(b("cmd-P").to_string(), "shift-cmd-p");
        for text in ["", "cmd", "cmd-", "cmd-foo", "cmd-p in nowhere", "cmd-p in terminalTabs", "mouse6", "f99", "cmd-k ctrl-c"] {
            assert_eq!(Binding::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn shown_as_macos_does() {
        for (text, label) in
            [("shift-cmd-p", "⇧⌘P"), ("ctrl-cmd-s", "⌃⌘S"), ("mouse4", "Mouse 4"), ("cmd-click", "⌘ Click"), ("alt-shift-middle-click", "⌥⇧ Middle click")]
        {
            assert_eq!(b(text).input.label(), label);
        }
    }

    #[test]
    fn what_typing_and_clicking_need_is_refused() {
        for text in ["a", "shift-a", "space", "enter", "shift-tab", "escape", "click"] {
            assert!(b(text).input.refusal().is_some(), "{text}");
        }
        for text in ["cmd-a", "alt-a", "f5", "shift-f5", "shift-click", "right-click", "middle-click", "mouse4"] {
            assert!(b(text).input.refusal().is_none(), "{text}");
        }
    }

    #[test]
    fn a_key_taken_from_another_command_leaves_it() {
        let (commands, mut chosen) = (commands(), Chosen::new());
        let found: Vec<&str> = clashes(&commands, &chosen, "nextProject", &b("cmd-p")).iter().map(|(c, _)| c.id.as_str()).collect();
        assert_eq!(found, ["quickOpen"]);
        bind(&commands, &mut chosen, "nextProject", None, b("cmd-p"));
        assert_eq!(shown(&commands, &chosen, "nextProject"), ["cmd-p"]);
        assert!(shown(&commands, &chosen, "quickOpen").is_empty());
        // Reset takes it back.
        reset(&commands, &mut chosen, "quickOpen");
        assert_eq!(shown(&commands, &chosen, "quickOpen"), ["cmd-p"]);
        assert!(chosen.is_empty(), "both are at their defaults, which are not written down: {chosen:?}");
    }

    #[test]
    fn a_key_shift_changes_is_the_same_key() {
        // As the keyboard reports ⇧⌘].
        let commands = commands();
        let found = clashes(&commands, &Chosen::new(), "nextProject", &b("cmd-}"));
        assert_eq!(found.first().map(|(c, _)| c.id.as_str()), Some("nextTerminal"));
    }

    #[test]
    fn places_apart_share_a_key_and_a_part_overlaps_anywhere() {
        let (commands, mut chosen) = (commands(), Chosen::new());
        bind(&commands, &mut chosen, "saveFile", None, b("cmd-k in editor"));
        assert_eq!(shown(&commands, &chosen, "clearTerminal"), ["cmd-k in terminal"], "a terminal isn't the editor");
        assert_eq!(shown(&commands, &chosen, "saveFile"), ["cmd-s", "cmd-k in editor"]);
        assert!(clashes(&commands, &chosen, "nextProject", &b("cmd-k in terminal")).iter().all(|(c, _)| c.id == "clearTerminal"));
        let over = clashes(&commands, &chosen, "nextProject", &b("cmd-k"));
        assert_eq!(over.len(), 2, "anywhere includes both");
        assert!(over.iter().all(|(_, k)| k.scope != Scope::Anywhere));
        bind(&commands, &mut chosen, "nextProject", None, b("cmd-k"));
        assert_eq!(shown(&commands, &chosen, "clearTerminal"), ["cmd-k in terminal"], "and they keep it, going first");
    }

    #[test]
    fn changing_adding_and_removing() {
        let (commands, mut chosen) = (commands(), Chosen::new());
        bind(&commands, &mut chosen, "biggerText", Some(&b("cmd-=")), b("ctrl-mouse4"));
        assert_eq!(shown(&commands, &chosen, "biggerText"), ["ctrl-mouse4", "cmd-+"], "in the place of the one changed");
        bind(&commands, &mut chosen, "biggerText", Some(&b("cmd-+")), b("ctrl-mouse4"));
        assert_eq!(shown(&commands, &chosen, "biggerText"), ["ctrl-mouse4"], "the same twice is once");
        unbind(&commands, &mut chosen, "biggerText", &b("ctrl-mouse4"));
        assert!(shown(&commands, &chosen, "biggerText").is_empty());
        assert_eq!(chosen.get("biggerText"), Some(&vec![]), "none is a choice too");
    }

    #[test]
    fn mistakes_in_the_file_are_reported_and_the_rest_applies() {
        let file = |json: &str| serde_json::from_str::<Chosen>(json).unwrap();
        assert!(problems(&Chosen::new()).is_empty());
        assert!(problems(&file(r#"{"nextProject": ["mouse5", "cmd-k in editor"], "quickOpen": []}"#)).is_empty());
        let bad = file(r#"{"nextProject": ["cmd-hello", "x", "mouse5"], "nope": ["cmd-u"], "newWindow": ["cmd-p"]}"#);
        let found = problems(&bad);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(found.iter().any(|p| p.contains("\"nope\"")));
        assert!(found.iter().any(|p| p.contains("⌘P is set for both \"New window\" and \"Go to file or terminal…\"")), "{found:?}");
        assert_eq!(shown(&commands(), &bad, "nextProject"), ["mouse5"]);
        let both = file(r#"{"nextProject": ["mouse5"], "previousProject": ["mouse5"]}"#);
        assert_eq!(problems(&both).len(), 1, "told once, not once for each");
    }

    #[test]
    fn a_part_of_the_window_goes_as_deep_as_anywhere() {
        // Anywhere counts as the deepest context, and of two as deep the one added later wins.
        let context = |names: &[&str]| names.iter().map(|n| KeyContext::parse(n).unwrap()).collect::<Vec<_>>();
        let depth = |scope: Scope, names: &[&str]| KeyBindingContextPredicate::parse(scope.context().unwrap()).unwrap().depth_of(&context(names));
        assert_eq!(depth(Scope::Terminal, &["Workspace", "Terminal"]), Some(2));
        assert_eq!(depth(Scope::Editor, &["Workspace", "Editor", "Input mode=editor"]), Some(3), "in a file's text");
        assert_eq!(depth(Scope::Editor, &["Workspace", "Editor", "TextView"]), Some(3), "in formatted Markdown");
        assert_eq!(depth(Scope::Editor, &["Workspace", "Editor"]), Some(2), "on a picture");
        assert_eq!(depth(Scope::Editor, &["Workspace", "Terminal"]), None);
        assert_eq!(depth(Scope::Editor, &["Workspace", "Input"]), None, "another text field is not the editor");
    }

    #[test]
    fn modifiers_on_their_own_are_not_keys() {
        assert!(["shift", "cmd", "ctrl", "alt", "fn", "", "control", "platform"].iter().all(|k| !super::is_key(k)));
        assert!(matches!(Input::parse("shift-cmd-é"), Some(Input::Key { .. })), "any letter is");
    }
}
