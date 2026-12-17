//! The Settings page: a screen of its own in the window, shown in place of the terminals, with its
//! sections listed on the left. Each change is written to settings.json at once, so the file stays
//! the one place settings live and editing it by hand still works.

use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable, Size as ControlSize};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::actions::CloseSettings;
use crate::bindings;
use crate::bindings_page::BindingsPage;
use crate::paths;
use crate::settings::{self, DEFAULT_FONT_SIZE, LinkBrowser, NewTerminalIn, ProjectList, Settings, ThemeChoice};
use crate::theme::{self, c, ca};
use crate::ui;
use crate::update::{self, Status, Updates};

pub enum SettingsEvent {
    Close,
    /// Open settings.json in the editor.
    OpenFile(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Appearance,
    Terminal,
    Projects,
    Bindings,
    File,
    Updates,
}

impl Section {
    pub const ALL: [Section; 6] = [Section::Appearance, Section::Terminal, Section::Projects, Section::Bindings, Section::File, Section::Updates];

    fn title(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Terminal => "Terminal",
            Section::Projects => "Projects",
            Section::Bindings => "Input bindings",
            Section::File => "Settings file",
            Section::Updates => "Updates",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Appearance => "icons/palette.svg",
            Section::Terminal => "icons/terminal.svg",
            Section::Projects => "icons/panel-left.svg",
            Section::Bindings => "icons/keyboard.svg",
            Section::File => "icons/file-text.svg",
            Section::Updates => "icons/circle-arrow-up.svg",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Section::Appearance => "How Tern looks.",
            Section::Terminal => "The text in your terminals, and the links in it.",
            Section::Projects => "Where your projects go, and what each one shows.",
            Section::Bindings => "The keys and mouse buttons for everything Tern does. Select one to change it.",
            Section::File => "Every setting lives in one JSON file. This page writes to it as you change things.",
            Section::Updates => "New versions of Tern, from its releases on GitHub.",
        }
    }

    /// The name tests use.
    pub fn key(self) -> &'static str {
        match self {
            Section::Appearance => "appearance",
            Section::Terminal => "terminal",
            Section::Projects => "projects",
            Section::Bindings => "bindings",
            Section::File => "file",
            Section::Updates => "updates",
        }
    }

    pub fn from_key(key: &str) -> Option<Section> {
        Section::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// Monospaced fonts offered in the font menu, when installed.
const MONO_FONTS: [&str; 12] = [
    "JetBrains Mono",
    "SF Mono",
    "Menlo",
    "Monaco",
    "Fira Code",
    "Cascadia Code",
    "Hack",
    "Source Code Pro",
    "IBM Plex Mono",
    "Iosevka",
    "Roboto Mono",
    "Courier New",
];

/// The text size range the page offers (⌘+ and ⌘− stay in it too).
const FONT_SIZES: std::ops::RangeInclusive<f32> = 9.0..=28.0;

pub struct SettingsPage {
    section: Section,
    focus: FocusHandle,
    /// The Input bindings section, from when it is first shown.
    bindings: Option<Entity<BindingsPage>>,
    /// The width of the list of sections: the terminal list's, so the page lines up with it.
    pub nav_width: f32,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SettingsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        SettingsPage { section: Section::Appearance, focus: cx.focus_handle(), bindings: None, nav_width: 220. }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// Whether a key or a mouse button is being chosen for a command.
    pub fn is_choosing(&self, cx: &App) -> bool {
        self.section == Section::Bindings && self.bindings.as_ref().is_some_and(|b| b.read(cx).is_choosing())
    }

    pub fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.stop_choosing(cx);
        cx.notify();
    }

    /// The page is left, or shows something else: the card asking for a key lets go of the keyboard.
    pub fn stop_choosing(&self, cx: &mut Context<Self>) {
        if let Some(b) = &self.bindings {
            b.update(cx, |b, cx| b.cancel(cx));
        }
    }

    fn nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let item = |s: Section, cx: &mut Context<Self>| {
            let on = self.section == s;
            div()
                .id(("settings-nav", s as usize))
                .flex()
                .items_center()
                .gap(px(9.))
                .h(px(32.))
                .px(px(10.))
                .rounded(px(7.))
                .text_size(px(13.))
                .when(on, |d| d.bg(c(theme::RAISED)).text_color(c(theme::TEXT)).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(c(theme::TEXT_SOFT)).hover(|st| st.bg(c(theme::HOVER)).text_color(c(theme::TEXT))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_section(s, cx)))
                .child(svg().path(s.icon()).size(px(16.)).text_color(if on { c(theme::AMBER) } else { c(theme::MUTED) }))
                .child(s.title())
        };
        div()
            .w(px(self.nav_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(c(theme::RAIL))
            .p(px(6.))
            .gap(px(2.))
            .child(
                div()
                    .id("settings-back")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(10.))
                    .mb(px(6.))
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(c(theme::MUTED))
                    .hover(|st| st.bg(c(theme::HOVER)).text_color(c(theme::TEXT)))
                    .tooltip(ui::tooltip("Back to the terminals (Esc)"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close)))
                    .child(svg().path("icons/arrow-left.svg").size(px(16.)).text_color(c(theme::MUTED)))
                    .child("Back to terminals"),
            )
            .child(div().px(px(10.)).pt(px(4.)).pb(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::FAINT)).child("SETTINGS"))
            .children(Section::ALL.map(|s| item(s, cx)))
            .into_any_element()
    }

    fn appearance(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Settings>().file.theme;
        let card = |id: &'static str, label: &'static str, choice: ThemeChoice, key: &'static str| {
            let on = theme == choice;
            let preview = match choice {
                ThemeChoice::Dark => preview(&theme::DARK, &theme::DARK),
                ThemeChoice::Light => preview(&theme::LIGHT, &theme::LIGHT),
                ThemeChoice::System => preview(&theme::LIGHT, &theme::DARK),
            };
            div()
                .id(id)
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(if on { c(theme::AMBER) } else { c(theme::LINE) })
                .when(on, |d| d.bg(ca(theme::AMBER, 0.06)))
                .when(!on, |d| d.hover(|st| st.border_color(c(theme::BORDER_HOVER))))
                .on_click(move |_, _, cx| crate::app::set_theme(key, cx))
                .child(preview)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.5))
                        .text_color(if on { c(theme::TEXT) } else { c(theme::TEXT_SOFT) })
                        .child(radio(on))
                        .child(label),
                )
        };
        let open = settings::path();
        vec![
            group(
                "Theme",
                vec![
                    div()
                        .flex()
                        .gap(px(12.))
                        .p(px(14.))
                        .child(card("theme-dark", "Dark", ThemeChoice::Dark, "dark"))
                        .child(card("theme-light", "Light", ThemeChoice::Light, "light"))
                        .child(card("theme-system", "Match system", ThemeChoice::System, "system"))
                        .into_any_element(),
                ],
            ),
            group(
                "Colours",
                vec![row(
                    "Your own colours",
                    "Change any colour of either theme in settings.json, under \"colors\", such as \"accent\": \"#e9a84c\".",
                    ui::small_button("edit-colors", "Edit in settings.json")
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::OpenFile(open.clone())))),
                )],
            ),
        ]
    }

    fn terminal(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>();
        let (wanted, family, size) = (s.file.font_family.clone(), s.mono_family.to_string(), s.file.font_size);
        let label = if wanted == "auto" { format!("Automatic ({family})") } else { family.clone() };
        let font_menu = Button::new("font-family").label(label).outline().with_size(ControlSize::Small).dropdown_menu(move |mut menu, _, cx| {
            let wanted = cx.global::<Settings>().file.font_family.clone();
            let names = cx.text_system().all_font_names();
            let installed = |f: &str| names.iter().any(|n| n == f);
            let pick = |label: String, value: String, on: bool| {
                PopupMenuItem::new(label).checked(on).on_click(move |_, _, cx| {
                    let value = value.clone();
                    settings::update(cx, |f| f.font_family = value);
                })
            };
            menu = menu.item(pick("Automatic".into(), "auto".into(), wanted == "auto")).separator();
            let mut fonts: Vec<&str> = MONO_FONTS.into_iter().filter(|f| installed(f)).collect();
            if wanted != "auto" && !fonts.contains(&wanted.as_str()) {
                fonts.push(wanted.as_str());
            }
            for f in fonts {
                menu = menu.item(pick(f.to_string(), f.to_string(), wanted == f));
            }
            menu
        });
        let set_size = |size: f32, cx: &mut App| settings::update(cx, |f| f.font_size = size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()));
        let chrome = s.file.open_links_in == LinkBrowser::Chrome;
        let open_in = |browser: LinkBrowser| Box::new(move |cx: &mut App| settings::update(cx, |f| f.open_links_in = browser));
        let links = row(
            "Open web links in",
            "⌘-click a link in a terminal to open it. Without Chrome installed, your default browser opens it.",
            segmented(vec![
                ("links-chrome", "Google Chrome", chrome, open_in(LinkBrowser::Chrome)),
                ("links-system", "Default browser", !chrome, open_in(LinkBrowser::System)),
            ]),
        );
        let text = group(
            "Text",
            vec![
                row("Font", "Automatic picks JetBrains Mono when installed, else SF Mono, else Menlo.", font_menu),
                row(
                    "Text size",
                    format!(
                        "{} and {} change it for now; {} comes back to this size.",
                        keys("biggerText", cx),
                        keys("smallerText", cx),
                        keys("defaultTextSize", cx)
                    ),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(size != DEFAULT_FONT_SIZE, |d| {
                            d.child(
                                div()
                                    .id("font-reset")
                                    .text_size(px(12.))
                                    .text_color(c(theme::BLUE))
                                    .hover(|st| st.text_color(c(theme::TEXT)))
                                    .on_click(move |_, _, cx| set_size(DEFAULT_FONT_SIZE, cx))
                                    .child("Reset"),
                            )
                        })
                        .child(stepper("font-size", format!("{size:.0}"), size > *FONT_SIZES.start(), size < *FONT_SIZES.end(), move |up, cx| {
                            set_size(size + if up { 1. } else { -1. }, cx)
                        })),
                ),
            ],
        );
        vec![text, group("Links", vec![links])]
    }

    fn projects(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = cx.global::<Settings>().file.terminal_list.clone();
        let top = l.projects == ProjectList::Top;
        let switch = |id: &'static str, on: bool, key: &'static str| {
            Switch::new(id).checked(on).on_click(move |_, _, cx| crate::app::toggle_list_detail(key, cx)).into_any_element()
        };
        let strength = l.color_strength;
        let set_strength = |v: f32, cx: &mut App| settings::update(cx, |f| f.terminal_list.color_strength = (v * 100.).round().clamp(0., 100.) / 100.);
        vec![
            group(
                "Layout",
                vec![row(
                    "Show projects",
                    if top {
                        "In a bar along the top. The shown project's terminals are tabs under it."
                    } else {
                        "In a list on the left. The shown project's terminals are tabs on top."
                    },
                    segmented(vec![
                        ("projects-left", "On the left", !top, Box::new(|cx: &mut App| crate::app::set_project_list("left", cx))),
                        ("projects-top", "On top", top, Box::new(|cx: &mut App| crate::app::set_project_list("top", cx))),
                    ]),
                )],
            ),
            group(
                "Workspaces",
                [
                    Some(row(
                        "Open sections as workspaces",
                        "Select a section's name to see all its projects together: every folder in Files, every repository in Git, every terminal as a tab. Off, a section is only a heading.",
                        Switch::new("workspaces").checked(l.workspaces).on_click(|on, _, cx| crate::app::set_workspaces(*on, cx)).into_any_element(),
                    )),
                    l.workspaces.then(|| {
                        let ask = l.workspace_new_terminal == NewTerminalIn::Ask;
                        row(
                            "New terminal opens in",
                            format!("Where + starts a terminal while a workspace is shown. {} always opens one in the shown tab's folder.", keys("newTerminal", cx)),
                            segmented(vec![
                                ("new-in-tab", "The shown tab's folder", !ask, Box::new(|cx: &mut App| crate::app::set_workspace_new_terminal("tab", cx))),
                                ("new-in-ask", "Ask each time", ask, Box::new(|cx: &mut App| crate::app::set_workspace_new_terminal("ask", cx))),
                            ]),
                        )
                    }),
                ]
                .into_iter()
                .flatten()
                .collect(),
            ),
            group(
                "Each project shows",
                // The bar along the top has room for names only; folder and branch are in its tooltips.
                [
                    (!top).then(|| row("Folder", "The folder it is in.", switch("show-folder", l.show_folder, "folder"))),
                    (!top).then(|| row("Branch", "The git branch checked out there.", switch("show-branch", l.show_branch, "branch"))),
                    Some(row("Running program", "What is running in it, such as a server or an AI agent.", switch("show-program", l.show_program, "program"))),
                ]
                .into_iter()
                .flatten()
                .collect(),
            ),
            group(
                "Colour",
                vec![row(
                    "Tint strength",
                    "How strongly a terminal's colour tints its tab. Pick a colour from a tab's menu.",
                    stepper("tint", format!("{:.0}%", strength * 100.), strength > 0., strength < 1., move |up, cx| {
                        set_strength(strength + if up { 0.04 } else { -0.04 }, cx)
                    }),
                )],
            ),
        ]
    }

    fn file(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let path = settings::path();
        let shown = paths::tildify(&path, &paths::home());
        let (open, reveal) = (path.clone(), path.clone());
        vec![group(
            "settings.json",
            vec![
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(14.))
                    .child(div().font_family("Menlo").text_size(px(12.)).text_color(c(theme::TEXT_SOFT)).child(shown))
                    .child(div().text_size(px(12.5)).text_color(c(theme::MUTED)).child(
                        "Your own colours, and keys Tern does not know yet, live only here. Saving the file applies it at once; a mistake in it is reported and the previous settings stay in use.",
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(ui::small_button("open-settings-file", "Open in editor").on_click(cx.listener(move |_, _, _, cx| {
                                settings::ensure_file(cx);
                                cx.emit(SettingsEvent::OpenFile(open.clone()))
                            })))
                            .child(ui::small_button("reveal-settings-file", "Show in Finder").on_click(move |_, _, cx| {
                                settings::ensure_file(cx);
                                cx.reveal_path(&reveal)
                            })),
                    )
                    .into_any_element(),
            ],
        )]
    }

    fn updates(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let auto = cx.global::<Settings>().file.check_for_updates;
        let u = cx.global::<Updates>();
        let installed = u.app.is_some();
        let (state, button): (String, Option<update::Action>) = match &u.status {
            _ if !installed => ("This is a development build, not an installed Tern.app, so it doesn't update itself.".into(), None),
            Status::Idle | Status::UpToDate => {
                let state = match &u.checked {
                    None => "Not checked yet.".into(),
                    Some(Ok(())) => "Up to date, as of the last check.".into(),
                    Some(Err(error)) if auto => format!("{error} Tern tries again in a few minutes."),
                    Some(Err(error)) => error.clone(),
                };
                (state, Some(("Check now", |cx| update::check(true, cx))))
            }
            Status::Checking => ("Checking…".into(), None),
            Status::Available(r) => (format!("Tern {} is available.", r.version), Some(("Update", update::install))),
            Status::Downloading(r) => (format!("Downloading Tern {} and checking it…", r.version), None),
            Status::Ready(r) => (format!("Tern {} is installed. Restart to use it.", r.version), Some(("Restart", update::restart))),
            Status::Failed { error, release } => (
                format!("The last attempt failed: {error}"),
                Some(if release.is_some() { ("Retry", update::install as fn(&mut App)) } else { ("Check now", |cx: &mut App| update::check(true, cx)) }),
            ),
        };
        let page = match &u.status {
            Status::Available(r) | Status::Ready(r) | Status::Downloading(r) => Some(r.page.clone()).filter(|p| !p.is_empty()),
            _ => None,
        };
        let controls = div()
            .flex()
            .gap(px(8.))
            .children(page.map(|url| ui::small_button("update-notes", "What's new").on_click(move |_, _, cx| cx.open_url(&url))))
            .children(button.map(|(label, run)| ui::small_button("update-now", label).on_click(move |_, _, cx| run(cx))));
        vec![group(
            "Version",
            vec![
                row(format!("Tern {}", update::current()), state, controls),
                row(
                    "Check automatically",
                    "Look for a new version a few seconds after Tern starts and every hour. Updating always waits for you.",
                    Switch::new("check-updates").checked(auto).on_click(|_, _, cx| settings::update(cx, |f| f.check_for_updates = !f.check_for_updates)),
                ),
            ],
        )]
    }

    /// Test hooks: "section" (a section's key), "toggle" ("folder", "branch", "program"),
    /// "font_size" (a number), "projects" ("left"/"top"), "open_file" (as "Open in editor").
    /// The Input bindings section's are BindingsPage::test_op's, after "bindings_".
    pub fn test_op(&mut self, op: &str, arg: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(op) = op.strip_prefix("bindings_") {
            self.bindings_page(window, cx).update(cx, |b, cx| b.test_op(op, arg, window, cx));
            return;
        }
        match op {
            "section" => {
                if let Some(s) = arg.as_str().and_then(Section::from_key) {
                    self.set_section(s, cx);
                }
            }
            "toggle" => crate::app::toggle_list_detail(arg.as_str().unwrap_or(""), cx),
            "font_size" => {
                let size = arg.as_f64().unwrap_or(DEFAULT_FONT_SIZE as f64) as f32;
                settings::update(cx, |f| f.font_size = size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()));
            }
            "projects" => crate::app::set_project_list(arg.as_str().unwrap_or("left"), cx),
            "workspaces" => crate::app::set_workspaces(arg.as_bool().unwrap_or(true), cx),
            "workspace_new_terminal" => crate::app::set_workspace_new_terminal(arg.as_str().unwrap_or("tab"), cx),
            "open_file" => {
                settings::ensure_file(cx);
                cx.emit(SettingsEvent::OpenFile(settings::path()));
            }
            _ => {}
        }
    }
}

impl SettingsPage {
    fn bindings_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<BindingsPage> {
        self.bindings.get_or_insert_with(|| cx.new(|cx| BindingsPage::new(window, cx))).clone()
    }

    /// What the Input bindings section shows, while it does.
    pub fn test_bindings(&self, cx: &App) -> Option<serde_json::Value> {
        self.bindings.as_ref().filter(|_| self.section == Section::Bindings).map(|b| b.read(cx).test_state(cx))
    }
}

/// What runs a command, or its name when nothing does, for a sentence.
fn keys(id: &str, cx: &App) -> String {
    bindings::shortcut(id, cx).unwrap_or_else(|| {
        let commands = &cx.global::<bindings::Bindings>().commands;
        commands.iter().find(|c| c.id == id).map(|c| format!("\"{}\"", c.label)).unwrap_or_default()
    })
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.section;
        let groups = match section {
            Section::Appearance => self.appearance(cx),
            Section::Terminal => self.terminal(cx),
            Section::Projects => self.projects(cx),
            Section::Bindings => vec![self.bindings_page(window, cx).into_any_element()],
            Section::File => self.file(cx),
            Section::Updates => self.updates(cx),
        };
        let card = self.bindings.clone().and_then(|b| b.update(cx, |b, cx| b.card(cx)));
        div()
            .id("settings-page")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &CloseSettings, _, cx| cx.emit(SettingsEvent::Close)))
            .relative()
            .size_full()
            .flex()
            .bg(c(theme::BG))
            .child(self.nav(cx))
            .child(ui::splitter_line())
            .child(
                div().id("settings-content").flex_1().min_w_0().h_full().overflow_y_scroll().child(
                    div()
                        .max_w(px(720.))
                        .px(px(36.))
                        .pt(px(28.))
                        .pb(px(40.))
                        .flex()
                        .flex_col()
                        .gap(px(22.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT_STRONG)).child(section.title()))
                                .child(div().text_size(px(13.)).text_color(c(theme::MUTED)).child(section.blurb())),
                        )
                        .children(groups),
                ),
            )
            .children(card)
    }
}

// ---------- building blocks ----------

/// A titled card of settings rows.
pub fn group(title: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    let n = rows.len();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::MUTED)).child(title))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .border_1()
                .border_color(c(theme::LINE))
                .bg(c(theme::SURFACE))
                .children(rows.into_iter().enumerate().map(move |(i, r)| div().when(i > 0 && i < n, |d| d.border_t_1().border_color(c(theme::LINE))).child(r))),
        )
        .into_any_element()
}

/// One setting: its name and what it does on the left, its control on the right.
fn row(title: impl Into<SharedString>, detail: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(20.))
        .px(px(16.))
        .py(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(13.)).text_color(c(theme::TEXT)).child(title.into()))
                .child(div().text_size(px(12.)).text_color(c(theme::MUTED)).child(detail.into())),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// One choice of a segmented control: its element id, its label, whether it is the one chosen, and
/// what choosing it does.
pub type Segment = (&'static str, &'static str, bool, Box<dyn Fn(&mut App)>);

/// Buttons side by side, one of them chosen.
pub fn segmented(options: Vec<Segment>) -> AnyElement {
    div()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .border_1()
        .border_color(c(theme::LINE))
        .bg(c(theme::BG))
        .children(options.into_iter().map(|(id, label, on, pick)| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(11.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.5))
                .when(on, |d| d.bg(c(theme::RAISED)).text_color(c(theme::TEXT)).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(c(theme::MUTED)).hover(|st| st.text_color(c(theme::TEXT))))
                .on_click(move |_, _, cx| pick(cx))
                .child(label)
        }))
        .into_any_element()
}

/// − value +
fn stepper(id: &'static str, value: String, can_down: bool, can_up: bool, step: impl Fn(bool, &mut App) + Clone + 'static) -> AnyElement {
    let button = |up: bool, enabled: bool| {
        let step = step.clone();
        div()
            .id((id, up as usize))
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .when(enabled, |d| d.hover(|st| st.bg(c(theme::RAISED))).on_click(move |_, _, cx| step(up, cx)))
            .when(!enabled, |d| d.opacity(0.35))
            .child(svg().path(if up { "icons/plus.svg" } else { "icons/minus.svg" }).size(px(14.)).text_color(c(theme::MUTED)))
    };
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(8.))
        .border_1()
        .border_color(c(theme::LINE))
        .bg(c(theme::BG))
        .child(button(false, can_down))
        .child(div().min_w(px(42.)).flex().justify_center().text_size(px(13.)).font_family("Menlo").text_color(c(theme::TEXT)).child(value))
        .child(button(true, can_up))
        .into_any_element()
}

fn radio(on: bool) -> AnyElement {
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if on { c(theme::AMBER) } else { c(theme::LINE_STRONG) })
        .when(on, |d| d.child(div().size(px(6.)).rounded_full().bg(c(theme::AMBER))))
        .into_any_element()
}

/// A small picture of a theme: its sidebar, a few lines of text and the accent. Given two palettes
/// it is split, left in the first, right in the second (for "Match system").
fn preview(left: &[u32; theme::COUNT], right: &[u32; theme::COUNT]) -> AnyElement {
    let half = |p: &[u32; theme::COUNT]| {
        let col = |t: theme::Token| rgb(p[t as usize]);
        div()
            .flex_1()
            .h_full()
            .flex()
            .bg(col(theme::BG))
            .child(div().w(px(18.)).h_full().bg(col(theme::RAIL)).border_r_1().border_color(col(theme::LINE)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .p(px(7.))
                    .child(div().w(px(26.)).h(px(4.)).rounded(px(2.)).bg(col(theme::AMBER)))
                    .child(div().w(px(40.)).h(px(4.)).rounded(px(2.)).bg(col(theme::TEXT_SOFT)))
                    .child(div().w(px(30.)).h(px(4.)).rounded(px(2.)).bg(col(theme::MUTED))),
            )
    };
    let same = std::ptr::eq(left, right);
    div()
        .h(px(58.))
        .flex()
        .rounded(px(6.))
        .overflow_hidden()
        .border_1()
        .border_color(c(theme::LINE))
        .child(half(left))
        .when(!same, |d| d.child(half(right)))
        .into_any_element()
}
