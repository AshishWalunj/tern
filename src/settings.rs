//! Settings, kept in `settings.json` next to the saved workspaces: theme, terminal font, where
//! the projects go and what their list shows, and colour overrides. The file is read at start and read again only when
//! it changes (checked with one file-status call, piggybacked on the 2-second open-file check), so
//! settings cost nothing while Tern sits idle. Changing a setting from a menu rewrites the file,
//! so the file always lists every option with its current value.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::{App, Global, SharedString, WindowAppearance};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::theme;

pub const DEFAULT_FONT_SIZE: f32 = 13.;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    /// Follow macOS: light or dark as the system appearance changes.
    System,
}

/// Where a window's projects go. Their terminals are always tabs on top of the terminal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectList {
    /// A list on the left, which can collapse to a square per project.
    #[default]
    Left,
    /// A bar across the window under the title bar.
    Top,
}

/// Where the tab bar's + opens a terminal while a workspace is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewTerminalIn {
    /// In the shown tab's project and folder, as ⌘T does.
    #[default]
    Tab,
    /// A menu of the workspace's projects to pick from.
    Ask,
}

/// What opens a web link clicked in a terminal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkBrowser {
    /// Google Chrome, or the default browser where it isn't installed.
    #[default]
    Chrome,
    /// The default browser.
    System,
}

/// Where the projects go, and what each project in the list shows under its name. (The key is
/// still `terminalList`: the list once held terminals, and renaming it would reset these.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TerminalList {
    pub projects: ProjectList,
    pub show_folder: bool,
    pub show_branch: bool,
    pub show_program: bool,
    /// How strongly a terminal's colour tints its row, 0–1.
    pub color_strength: f32,
    /// A section opens as one workspace: its projects' folders in Files, their repositories in Git
    /// and their terminals as tabs, together. Off, a section is only a heading.
    pub workspaces: bool,
    pub workspace_new_terminal: NewTerminalIn,
}

impl Default for TerminalList {
    fn default() -> Self {
        TerminalList {
            projects: ProjectList::Left,
            show_folder: true,
            show_branch: true,
            show_program: true,
            color_strength: 0.16,
            workspaces: false,
            workspace_new_terminal: NewTerminalIn::Tab,
        }
    }
}

/// Colours to use instead of the theme's, by token name (theme::NAMES): `"accent": "#e9a84c"`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverrides {
    pub dark: BTreeMap<String, String>,
    pub light: BTreeMap<String, String>,
}

/// The contents of settings.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsFile {
    pub theme: ThemeChoice,
    /// "auto": JetBrains Mono when installed, else SF Mono, else Menlo.
    pub font_family: String,
    pub font_size: f32,
    pub terminal_list: TerminalList,
    pub colors: ColorOverrides,
    /// Keys and mouse buttons of commands changed from their defaults (src/bindings.rs).
    pub bindings: crate::bindings::Chosen,
    pub open_links_in: LinkBrowser,
    /// Look for a new release when Tern starts and every six hours.
    pub check_for_updates: bool,
    /// Keys Tern does not know, kept so rewriting the file does not lose them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for SettingsFile {
    fn default() -> Self {
        SettingsFile {
            theme: ThemeChoice::default(),
            font_family: "auto".into(),
            font_size: DEFAULT_FONT_SIZE,
            terminal_list: TerminalList::default(),
            colors: ColorOverrides::default(),
            bindings: Default::default(),
            open_links_in: LinkBrowser::default(),
            check_for_updates: true,
            other: Map::new(),
        }
    }
}

/// Parse settings.json. A syntax error rejects the whole file; anything else wrong (an unknown
/// key or colour, an out-of-range number) is repaired and reported, and the rest still applies.
pub fn parse(text: &str) -> Result<(SettingsFile, Vec<String>), String> {
    if text.trim().is_empty() {
        return Ok((SettingsFile::default(), vec![]));
    }
    let mut file: SettingsFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut problems = vec![];
    for key in file.other.keys() {
        problems.push(format!("Unknown setting \"{key}\"."));
    }
    if !(6. ..=40.).contains(&file.font_size) {
        problems.push(format!("fontSize {} is outside 6–40.", file.font_size));
        file.font_size = file.font_size.clamp(6., 40.);
    }
    let strength = &mut file.terminal_list.color_strength;
    if !(0. ..=1.).contains(strength) {
        problems.push(format!("terminalList.colorStrength {strength} is outside 0–1."));
        *strength = strength.clamp(0., 1.);
    }
    for (mode, map) in [("dark", &file.colors.dark), ("light", &file.colors.light)] {
        for (name, value) in map {
            if theme::token_index(name).is_none() {
                problems.push(format!("colors.{mode}: unknown colour \"{name}\". Known colours: {}.", theme::NAMES.join(", ")));
            } else if parse_hex(value).is_none() {
                problems.push(format!("colors.{mode}.{name}: \"{value}\" is not a colour like \"#e9a84c\"."));
            }
        }
    }
    problems.extend(crate::bindings::problems(&file.bindings));
    Ok((file, problems))
}

/// "#rrggbb" or "rrggbb".
pub fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten()
}

/// The theme's colours with the file's overrides for that theme on top.
pub fn palette(file: &SettingsFile, dark: bool) -> [u32; theme::COUNT] {
    let (mut palette, overrides) = if dark { (theme::DARK, &file.colors.dark) } else { (theme::LIGHT, &file.colors.light) };
    for (name, value) in overrides {
        if let (Some(i), Some(hex)) = (theme::token_index(name), parse_hex(value)) {
            palette[i] = hex;
        }
    }
    palette
}

pub struct Settings {
    pub file: SettingsFile,
    /// The terminal font in use.
    pub mono_family: SharedString,
    /// The terminal text size in use (⌘+ and ⌘- change it for this session).
    pub font_size: f32,
    path: PathBuf,
    modified: Option<SystemTime>,
    checked: Instant,
}

impl Global for Settings {}

pub fn path() -> PathBuf {
    crate::store::data_dir().join("settings.json")
}

fn modified(path: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// JetBrains Mono when installed, else SF Mono, else Menlo (always present on macOS).
fn font_family(wanted: &str, cx: &App) -> SharedString {
    let names = cx.text_system().all_font_names();
    let installed = |f: &str| names.iter().any(|n| n == f);
    if wanted != "auto" && installed(wanted) {
        return wanted.to_string().into();
    }
    ["JetBrains Mono", "SF Mono", "Menlo"].into_iter().find(|f| installed(f)).unwrap_or("Menlo").into()
}

/// Read settings.json and apply it. Called once at start, before any window opens.
pub fn init(cx: &mut App) {
    let path = path();
    let modified = modified(&path);
    let (file, problems) = match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text).unwrap_or_else(|e| (SettingsFile::default(), vec![e])),
        Err(_) => (SettingsFile::default(), vec![]),
    };
    for p in &problems {
        eprintln!("tern: settings.json: {p}");
    }
    let mono_family = font_family(&file.font_family, cx);
    let font_size = file.font_size;
    cx.set_global(Settings { file, mono_family, font_size, path, modified, checked: Instant::now() });
    apply(cx);
}

/// Whether the theme in use is dark.
fn wants_dark(file: &SettingsFile, cx: &App) -> bool {
    match file.theme {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::System => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

/// Fill the colour table from the settings and redraw every window.
pub fn apply(cx: &mut App) {
    let file = &cx.global::<Settings>().file;
    let dark = wants_dark(file, cx);
    let appearance = match file.theme {
        ThemeChoice::Dark => Some(WindowAppearance::Dark),
        ThemeChoice::Light => Some(WindowAppearance::Light),
        ThemeChoice::System => None,
    };
    theme::set_palette(&palette(file, dark), dark);
    // Native parts (window buttons, alerts, the file picker) follow the same choice.
    cx.set_window_appearance(appearance);
    theme::apply(cx);
    // Before the menus, which show the keys.
    crate::bindings::apply(cx);
    if cx.has_global::<crate::app::AppState>() {
        crate::app::set_menus(cx);
    }
    cx.refresh_windows();
}

/// The system went light or dark. Only matters when following it.
pub fn appearance_changed(cx: &mut App) {
    let file = &cx.global::<Settings>().file;
    if file.theme == ThemeChoice::System && wants_dark(file, cx) != theme::is_dark() {
        apply(cx);
    }
}

/// Reload settings.json if it changed. Cheap (one file-status call) and throttled, so every
/// window's periodic check can call it.
pub fn check_file(cx: &mut App) {
    if cx.global::<Settings>().checked.elapsed() >= Duration::from_millis(1500) {
        check_file_now(cx);
    }
}

/// Reload settings.json now if it changed (after the editor saved a file).
pub fn check_file_now(cx: &mut App) {
    let s = cx.global::<Settings>();
    let path = s.path.clone();
    let before = s.modified;
    cx.global_mut::<Settings>().checked = Instant::now();
    let now = modified(&path);
    if now != before {
        cx.global_mut::<Settings>().modified = now;
        reload(cx);
    }
}

/// Read settings.json again. Problems are shown in the frontmost window.
fn reload(cx: &mut App) {
    let path = cx.global::<Settings>().path.clone();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    match parse(&text) {
        Ok((file, problems)) => {
            let family = font_family(&file.font_family, cx);
            let s = cx.global_mut::<Settings>();
            if s.file.font_size != file.font_size {
                s.font_size = file.font_size;
            }
            s.mono_family = family;
            s.file = file;
            apply(cx);
            if !problems.is_empty() {
                report(&problems.join("\n"), cx);
            }
        }
        Err(e) => report(&format!("{e}\n\nThe previous settings stay in use until the file is fixed."), cx),
    }
}

fn report(detail: &str, cx: &mut App) {
    eprintln!("tern: settings.json: {detail}");
    let detail = detail.to_string();
    // Deferred: the check runs inside a window's update, and that window cannot be updated again.
    cx.defer(move |cx| {
        let Some(window) = cx.active_window().or_else(|| cx.windows().into_iter().next()) else { return };
        let _ = window.update(cx, |_, window, cx| {
            // Shown at once; with only OK to press, its answer is not waited for.
            drop(window.prompt(gpui_kit::PromptLevel::Warning, "settings.json has a problem", Some(&detail), &["OK"], cx));
        });
    });
}

/// Change settings from the app (a menu or the Settings page), write the file and apply.
pub fn update(cx: &mut App, f: impl FnOnce(&mut SettingsFile)) {
    let s = cx.global_mut::<Settings>();
    let (family, size) = (s.file.font_family.clone(), s.file.font_size);
    f(&mut s.file);
    if let Err(e) = write(&s.path, &s.file) {
        eprintln!("tern: could not save settings: {e}");
    }
    s.modified = modified(&s.path);
    // A new default text size or font applies at once, as a re-read file would.
    if s.file.font_size != size {
        s.font_size = s.file.font_size;
    }
    if s.file.font_family != family {
        let wanted = s.file.font_family.clone();
        let mono = font_family(&wanted, cx);
        cx.global_mut::<Settings>().mono_family = mono;
    }
    apply(cx);
}

fn write(path: &PathBuf, file: &SettingsFile) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut text = serde_json::to_vec_pretty(file)?;
    text.push(b'\n');
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The settings file, created with every option at its current value if it does not exist yet.
pub fn ensure_file(cx: &mut App) -> PathBuf {
    let s = cx.global_mut::<Settings>();
    if !s.path.exists() {
        if let Err(e) = write(&s.path, &s.file) {
            eprintln!("tern: could not create settings: {e}");
        }
        s.modified = modified(&s.path);
    }
    s.path.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_partial_files_use_defaults() {
        assert_eq!(parse("").unwrap().0, SettingsFile::default());
        let (f, problems) = parse(r#"{"theme":"light","terminalList":{"showBranch":false}}"#).unwrap();
        assert!(problems.is_empty());
        assert_eq!(f.theme, ThemeChoice::Light);
        assert!(!f.terminal_list.show_branch);
        assert!(f.terminal_list.show_folder, "unset keys keep their defaults");
        assert_eq!(f.font_size, DEFAULT_FONT_SIZE);
    }

    #[test]
    fn syntax_errors_reject_the_file() {
        assert!(parse(r#"{"theme": "light",}"#).is_err());
        assert!(parse(r#"{"theme": "sepia"}"#).is_err());
        assert!(parse(r#"{"terminalList": {"projects": "right"}}"#).is_err());
    }

    #[test]
    fn links_open_in_chrome_unless_told_otherwise() {
        assert_eq!(parse("{}").unwrap().0.open_links_in, LinkBrowser::Chrome);
        let (f, problems) = parse(r#"{"openLinksIn": "system"}"#).unwrap();
        assert_eq!((f.open_links_in, problems.len()), (LinkBrowser::System, 0));
        assert!(parse(r#"{"openLinksIn": "/bin/sh"}"#).is_err());
    }

    #[test]
    fn projects_on_the_left_or_on_top() {
        assert_eq!(parse("{}").unwrap().0.terminal_list.projects, ProjectList::Left);
        let (f, problems) = parse(r#"{"terminalList": {"projects": "top"}}"#).unwrap();
        assert!(problems.is_empty());
        assert_eq!(f.terminal_list.projects, ProjectList::Top);
        assert!(f.terminal_list.show_branch, "the other list settings keep their defaults");
    }

    #[test]
    fn the_old_terminal_layout_is_ignored() {
        // "layout" chose a list of terminals or tabs; terminals are always tabs now.
        for old in ["list", "tabs", "grid"] {
            let (f, problems) = parse(&format!(r#"{{"terminalList": {{"layout": "{old}", "showBranch": false}}}}"#)).unwrap();
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(f.terminal_list.projects, ProjectList::Left);
            assert!(!f.terminal_list.show_branch, "the rest of the list's settings still apply");
            assert!(!serde_json::to_string(&f).unwrap().contains("layout"), "rewriting the file drops it");
        }
    }

    #[test]
    fn repairs_and_reports_bad_values() {
        let (f, problems) = parse(
            r##"{"fontSize": 99, "themes": "x", "terminalList": {"colorStrength": 3},
                "colors": {"dark": {"accent": "#112233", "nope": "#000000", "text": "blue"}}}"##,
        )
        .unwrap();
        assert_eq!(f.font_size, 40.);
        assert_eq!(f.terminal_list.color_strength, 1.);
        assert_eq!(problems.len(), 5, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("\"themes\"")));
        assert!(problems.iter().any(|p| p.contains("\"nope\"")));
    }

    #[test]
    fn overrides_replace_only_their_colours() {
        let (f, _) = parse(r##"{"colors": {"dark": {"accent": "#112233", "terminalRed": "ff0000"}, "light": {"background": "#ffffff"}}}"##).unwrap();
        let dark = palette(&f, true);
        assert_eq!(dark[theme::AMBER as usize], 0x112233);
        assert_eq!(dark[theme::ANSI_RED as usize], 0xff0000);
        assert_eq!(dark[theme::BG as usize], theme::DARK[theme::BG as usize]);
        let light = palette(&f, false);
        assert_eq!(light[theme::BG as usize], 0xffffff);
        assert_eq!(light[theme::AMBER as usize], theme::LIGHT[theme::AMBER as usize]);
    }

    #[test]
    fn rewriting_keeps_unknown_keys() {
        let (mut f, _) = parse(r#"{"theme":"system","myNote":"hi"}"#).unwrap();
        f.terminal_list.show_folder = false;
        let text = serde_json::to_string(&f).unwrap();
        let (again, _) = parse(&text).unwrap();
        assert_eq!(again.theme, ThemeChoice::System);
        assert!(!again.terminal_list.show_folder);
        assert_eq!(again.other.get("myNote"), Some(&Value::String("hi".into())));
    }
}
