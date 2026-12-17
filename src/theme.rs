//! Tern's colours. Dark is a slate room with one amber light; light is paper with the same amber.
//!
//! Every colour is a named token. The active theme's values sit in one table of atomics, so a
//! colour lookup is a single load and switching theme (or applying the colours a user set in
//! settings.json) is filling the table again and redrawing. Nothing is cached per view.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Rgba, px, rgb};

macro_rules! tokens {
    ($($token:ident $key:literal $dark:literal $light:literal,)*) => {
        /// A colour role. Its value depends on the theme.
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Token { $($token),* }

        pub const COUNT: usize = [$(Token::$token),*].len();
        /// Each token's name in settings.json, in token order.
        pub const NAMES: [&str; COUNT] = [$($key),*];
        pub const DARK: [u32; COUNT] = [$($dark),*];
        pub const LIGHT: [u32; COUNT] = [$($light),*];
    };
}

tokens! {
    BG                 "background"             0x171b24 0xfbfbfc,
    RAIL               "sidebar"                0x1b202b 0xf0f2f5,
    RAISED             "selected"               0x252c3a 0xe1e5ec,
    HOVER              "hover"                  0x202633 0xe8ebf0,
    SURFACE            "surface"                0x1f2431 0xffffff,
    LINE               "border"                 0x2a3140 0xdce1e8,
    LINE_STRONG        "borderStrong"           0x364056 0xc6cdd8,
    BORDER_HOVER       "borderHover"            0x4a5570 0xa9b2c1,
    TEXT               "text"                   0xd8dde6 0x1d2330,
    TEXT_SOFT          "textSoft"               0xc4cbd6 0x394151,
    TEXT_STRONG        "textStrong"             0xf4f6fa 0x0b0f16,
    MUTED              "muted"                  0x8f98aa 0x5b6476,
    FAINT              "faint"                  0x5f687b 0x8a92a2,
    AMBER              "accent"                 0xe9a84c 0xb06d10,
    AMBER_HOVER        "accentHover"            0xf0b562 0xbf7a1a,
    AMBER_ACTIVE       "accentActive"           0xd9983c 0x995d0b,
    ON_AMBER           "onAccent"               0x1d1505 0xffffff,
    SELECTION          "selection"              0x3a5a80 0xb3cdef,
    MATCH              "searchMatch"            0x5a4a26 0xf5d891,
    OVERLAY            "overlay"                0xffffff 0x000000,
    ACTIVE_LINE        "editorActiveLine"       0x1d2230 0xf0f2f6,
    LINE_NUMBER        "editorLineNumber"       0x465064 0xa6aebb,
    LINE_NUMBER_ACTIVE "editorActiveLineNumber" 0x9aa3b5 0x4b5465,
    RED                "red"                    0xe5806f 0xc4473a,
    ORANGE             "orange"                 0xf09a5a 0xc2621c,
    YELLOW             "yellow"                 0xe9c46a 0xa07800,
    GREEN              "green"                  0x8cc67a 0x3a8735,
    CYAN               "cyan"                   0x6cc4c4 0x1c8585,
    BLUE               "blue"                   0x7fb0e6 0x2d6bb0,
    VIOLET             "violet"                 0xc792ea 0x8549c0,
    PINK               "pink"                   0xee8fb8 0xc0427a,
    GRAY               "gray"                   0x8f98aa 0x6b7385,
    // The terminal's 16 colours, in ANSI order.
    ANSI_BLACK          "terminalBlack"         0x2a3140 0x2b3140,
    ANSI_RED            "terminalRed"           0xe5806f 0xc4473a,
    ANSI_GREEN          "terminalGreen"         0x8cc67a 0x3a8735,
    ANSI_YELLOW         "terminalYellow"        0xe9c46a 0x9a6f00,
    ANSI_BLUE           "terminalBlue"          0x7fb0e6 0x2d6bb0,
    ANSI_MAGENTA        "terminalMagenta"       0xc792ea 0x8549c0,
    ANSI_CYAN           "terminalCyan"          0x6cc4c4 0x1c8585,
    ANSI_WHITE          "terminalWhite"         0xc8cfdb 0x7a8291,
    ANSI_BRIGHT_BLACK   "terminalBrightBlack"   0x606a7e 0x5b6476,
    ANSI_BRIGHT_RED     "terminalBrightRed"     0xf09a8b 0xd65a4c,
    ANSI_BRIGHT_GREEN   "terminalBrightGreen"   0xa6d996 0x4a9c44,
    ANSI_BRIGHT_YELLOW  "terminalBrightYellow"  0xf2d389 0xb08400,
    ANSI_BRIGHT_BLUE    "terminalBrightBlue"    0x9cc5f0 0x3d7fc6,
    ANSI_BRIGHT_MAGENTA "terminalBrightMagenta" 0xd8acf2 0x9a5fd4,
    ANSI_BRIGHT_CYAN    "terminalBrightCyan"    0x8ed8d8 0x2a9898,
    ANSI_BRIGHT_WHITE   "terminalBrightWhite"   0xf2f4f8 0x9aa2b0,
}

pub use Token::*;

/// The active colours, one per token. Starts dark; settings::apply fills it.
static CURRENT: [AtomicU32; COUNT] = {
    let mut table = [const { AtomicU32::new(0) }; COUNT];
    let mut i = 0;
    while i < COUNT {
        table[i] = AtomicU32::new(DARK[i]);
        i += 1;
    }
    table
};
static IS_DARK: AtomicBool = AtomicBool::new(true);

/// The accent and the colours made from it. A project's colour can stand in for them.
const ACCENT: [Token; 4] = [AMBER, AMBER_HOVER, AMBER_ACTIVE, ON_AMBER];
/// The theme's own accent (with the user's overrides), kept while a project's colour stands in.
static BASE_ACCENT: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// The colour given to the component library's accent, or NO_ACCENT for the theme's own.
static COMPONENT_ACCENT: AtomicU8 = AtomicU8::new(NO_ACCENT);
const NO_ACCENT: u8 = u8::MAX;

/// Make `palette` the active colours.
pub fn set_palette(palette: &[u32; COUNT], dark: bool) {
    for (slot, value) in CURRENT.iter().zip(palette) {
        slot.store(*value, Relaxed);
    }
    for (base, token) in BASE_ACCENT.iter().zip(ACCENT) {
        base.store(palette[token as usize], Relaxed);
    }
    IS_DARK.store(dark, Relaxed);
}

/// The accent colours for `color`, a project's colour token, or the theme's own with None:
/// accent, hover (a little lighter), pressed (a little darker), and text on it (the theme's).
fn accent_values(color: Option<Token>) -> [u32; 4] {
    let base = |i: usize| BASE_ACCENT[i].load(Relaxed);
    match color {
        None => [base(0), base(1), base(2), base(3)],
        Some(token) => {
            let a = CURRENT[token as usize].load(Relaxed);
            [a, mix(a, 0xffffff, 0.1), mix(a, 0x000000, 0.08), base(3)]
        }
    }
}

/// The theme's own accent, whatever project's colour stands in for it now: for something that
/// belongs to a project with no colour, drawn while another project is shown.
pub fn own_accent() -> u32 {
    BASE_ACCENT[0].load(Relaxed)
}

/// Make `color` (a project's colour token) the accent, or the theme's own accent with None: the
/// terminal cursor, the active row's marker, the Files and Git buttons and the rest that use it.
/// Each window calls this as it starts drawing, so each shows its own project's colour; colours
/// are read only while drawing, so this is four stores a frame and no extra redraw.
pub fn set_accent(color: Option<Token>) {
    for (token, value) in ACCENT.iter().zip(accent_values(color)) {
        CURRENT[*token as usize].store(value, Relaxed);
    }
}

/// Give the component library (the editor's caret, switches, buttons) `color` as its accent, or
/// the theme's own with None. Its colours are one set for the whole app, so this follows the
/// window in front; nothing happens when the colour is already set.
pub fn set_component_accent(color: Option<Token>, cx: &mut App) {
    let code = color.map_or(NO_ACCENT, |t| t as u8);
    if COMPONENT_ACCENT.swap(code, Relaxed) != code {
        Theme::update(cx, |t| component_accent(t, color));
    }
}

fn component_accent(t: &mut Theme, color: Option<Token>) {
    let [accent, hover, active, on] = accent_values(color).map(|v| -> Hsla { rgb(v).into() });
    let k = &mut t.colors;
    k.primary = accent;
    k.primary_hover = hover;
    k.primary_active = active;
    k.primary_foreground = on;
    k.caret = accent;
    let mut ring = accent;
    ring.a = 0.6;
    k.ring = ring;
}

pub fn is_dark() -> bool {
    IS_DARK.load(Relaxed)
}

/// The token named `name` in settings.json.
pub fn token_index(name: &str) -> Option<usize> {
    NAMES.iter().position(|n| *n == name)
}

pub fn hex(token: Token) -> u32 {
    CURRENT[token as usize].load(Relaxed)
}

/// ANSI colour 0–15.
pub fn ansi(index: usize) -> u32 {
    CURRENT[ANSI_BLACK as usize + index.min(15)].load(Relaxed)
}

pub fn c(token: Token) -> Hsla {
    rgb(hex(token)).into()
}

pub fn ca(token: Token, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(hex(token)).into();
    h.a = alpha;
    h
}

/// A fixed colour, the same in every theme.
pub fn hexa(hex: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(hex).into();
    h.a = alpha;
    h
}

/// A QR code's colours, the same in every theme: a camera looks for dark squares on white.
pub const QR_LIGHT: Hsla = Hsla { h: 0., s: 0., l: 1., a: 1. };
pub const QR_DARK: Hsla = Hsla { h: 0., s: 0., l: 0., a: 1. };

/// `token`'s colour with some of `with` mixed in, for a surface of its own.
pub fn tinted(token: Token, with: Token, t: f32) -> Hsla {
    hexa(mix(hex(token), hex(with), t), 1.)
}

pub fn rgba(r: u8, g: u8, b: u8) -> Hsla {
    Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a: 1. }.into()
}

/// `a` moved `t` of the way towards `b` (0 = a, 1 = b).
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |v: u32, shift: u32| ((v >> shift) & 0xff) as f32;
    let one = |shift: u32| ((ch(a, shift) + (ch(b, shift) - ch(a, shift)) * t).round() as u32) << shift;
    one(16) | one(8) | one(0)
}

/// Colour a terminal or group can be marked with (store::TAB_COLORS).
pub fn tab_color(name: &str) -> Option<Token> {
    Some(match name {
        "red" => RED,
        "orange" => ORANGE,
        "yellow" => YELLOW,
        "green" => GREEN,
        "cyan" => CYAN,
        "blue" => BLUE,
        "violet" => VIOLET,
        "pink" => PINK,
        "gray" => GRAY,
        _ => return None,
    })
}

/// The colour a new group gets: the first one no other group uses.
pub fn next_group_color(used: &[Option<String>]) -> String {
    let order = ["blue", "green", "violet", "orange", "pink", "cyan", "yellow", "red", "gray"];
    order.iter().find(|c| !used.iter().any(|u| u.as_deref() == Some(**c))).unwrap_or(&"blue").to_string()
}

/// Give the component library (buttons, menus, inputs, the code editor) the active colours.
pub fn apply(cx: &mut App) {
    Theme::change(if is_dark() { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        let k = &mut t.colors;
        k.background = c(BG);
        k.foreground = c(TEXT);
        k.border = c(LINE);
        k.muted = c(RAISED);
        k.muted_foreground = c(MUTED);
        k.accent = c(RAISED);
        k.accent_foreground = c(TEXT);
        k.primary = c(AMBER);
        k.primary_hover = c(AMBER_HOVER);
        k.primary_active = c(AMBER_ACTIVE);
        k.primary_foreground = c(ON_AMBER);
        k.secondary = c(RAISED);
        k.secondary_hover = c(LINE_STRONG);
        k.secondary_active = c(LINE_STRONG);
        k.secondary_foreground = c(TEXT);
        k.caret = c(AMBER);
        k.ring = ca(AMBER, 0.6);
        k.selection = ca(SELECTION, 0.8);
        k.input = c(LINE_STRONG);
        k.list = c(RAIL);
        k.list_hover = c(HOVER);
        k.list_active = c(RAISED);
        k.list_active_border = c(RAISED);
        k.popover = c(SURFACE);
        k.popover_foreground = c(TEXT);
        k.sidebar = c(RAIL);
        k.sidebar_border = c(LINE);
        k.sidebar_foreground = c(TEXT);
        k.tab_bar = c(RAIL);
        k.tab = c(RAIL);
        k.tab_active = c(BG);
        k.tab_foreground = c(MUTED);
        k.tab_active_foreground = c(TEXT);
        k.title_bar = c(RAIL);
        k.title_bar_border = c(LINE);
        k.scrollbar = Hsla::transparent_black();
        k.scrollbar_thumb = ca(OVERLAY, if is_dark() { 0.08 } else { 0.14 });
        k.scrollbar_thumb_hover = ca(OVERLAY, if is_dark() { 0.16 } else { 0.24 });
        k.window_border = c(LINE);
        // Markdown shown formatted.
        k.link = c(BLUE);
        k.link_hover = c(BLUE);
        k.link_active = c(BLUE);
        k.table_head = c(RAISED);
        k.table_head_foreground = c(TEXT);
        k.table_hover = c(HOVER);
        // The code editor takes its own colours from the syntax theme.
        let mut ht = (*t.highlight_theme).clone();
        ht.style.editor_background = Some(c(BG));
        ht.style.editor_gutter_background = Some(c(BG));
        ht.style.editor_foreground = Some(c(TEXT));
        ht.style.editor_active_line = Some(c(ACTIVE_LINE));
        ht.style.editor_line_number = Some(c(LINE_NUMBER));
        ht.style.editor_active_line_number = Some(c(LINE_NUMBER_ACTIVE));
        t.highlight_theme = std::sync::Arc::new(ht);
        // A steady caret: measured, a blinking one kept about 100 MB of graphics memory while the
        // editor had focus (and cost CPU in the Electron version too).
        t.cursor_blink = gpui_kit::component::input::CursorBlink::steady();
        t.radius = px(6.);
        t.font_size = px(13.);
        t.mono_font_family = "Menlo".into();
        t.mono_font_size = px(13.);
        // The project colour the window in front gave the accent, if any.
        let code = COMPONENT_ACCENT.load(Relaxed);
        if let Some(token) = PROJECT_COLORS.into_iter().find(|tk| *tk as u8 == code) {
            component_accent(t, Some(token));
        }
    });
}

/// The colours a project can have (tab_color), to read back the component accent's number.
const PROJECT_COLORS: [Token; 9] = [RED, ORANGE, YELLOW, GREEN, CYAN, BLUE, VIOLET, PINK, GRAY];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_names_are_unique_and_ansi_is_last() {
        let mut names = NAMES.to_vec();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), COUNT);
        assert_eq!(ANSI_BRIGHT_WHITE as usize, COUNT - 1);
        assert_eq!(ANSI_BRIGHT_WHITE as usize - ANSI_BLACK as usize, 15);
    }

    #[test]
    fn a_project_colour_stands_in_for_the_accent() {
        set_palette(&DARK, true);
        set_accent(Some(BLUE));
        assert_eq!(hex(AMBER), DARK[BLUE as usize]);
        assert_eq!(hex(AMBER_HOVER), mix(DARK[BLUE as usize], 0xffffff, 0.1));
        assert_eq!(hex(ON_AMBER), DARK[ON_AMBER as usize], "text on the accent stays the theme's");
        assert_eq!(hex(BLUE), DARK[BLUE as usize], "the colour itself is unchanged");
        set_accent(None);
        assert_eq!([hex(AMBER), hex(AMBER_HOVER), hex(AMBER_ACTIVE)], [DARK[AMBER as usize], DARK[AMBER_HOVER as usize], DARK[AMBER_ACTIVE as usize]]);
    }

    #[test]
    fn mix_moves_between_colours() {
        assert_eq!(mix(0x000000, 0xffffff, 0.), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.), 0xffffff);
        assert_eq!(mix(0x204060, 0x204060, 0.5), 0x204060);
        assert_eq!(mix(0x000000, 0x646464, 0.5), 0x323232);
    }
}
