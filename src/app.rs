//! App-wide state: saved workspaces, which window shows which workspace, menus and shortcuts.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::settings::{self, ListLayout, Settings, ThemeChoice};
use crate::store::{Store, Workspace, now_ms};
use crate::welcome::WelcomeView;
use crate::workspace::WorkspaceView;

pub use crate::actions::*;

pub struct AppState {
    pub store: Store,
    /// Open windows and the workspace each shows (None for the welcome screen).
    pub windows: Vec<(AnyWindowHandle, Option<String>)>,
    /// The workspace view in each workspace window.
    pub views: Vec<(AnyWindowHandle, WeakEntity<WorkspaceView>)>,
    /// Folder holding the `tern` shell command, added to each terminal's PATH.
    pub cli_dir: Option<PathBuf>,
    save_pending: bool,
}

impl Global for AppState {}

impl AppState {
    pub fn new() -> Self {
        AppState { store: Store::open_default(), windows: vec![], views: vec![], cli_dir: find_cli_dir(), save_pending: false }
    }
}

/// `Tern.app/Contents/Resources/bin` when packaged; in development, the project's `bin/`, found by
/// walking up from the executable (target/debug/tern), so moving the project does not break it.
fn find_cli_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let packaged = exe.parent()?.parent()?.join("Resources/bin");
    if packaged.join("tern").exists() {
        return Some(packaged);
    }
    exe.ancestors().take(6).find(|dir| dir.join("Cargo.toml").exists() && dir.join("bin/tern").exists()).map(|dir| dir.join("bin"))
}

/// Write workspaces to disk soon, batching changes made close together.
pub fn schedule_save(cx: &mut App) {
    if cx.global::<AppState>().save_pending {
        return;
    }
    cx.global_mut::<AppState>().save_pending = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(300)).await;
        let _ = cx.update(|cx| save_now(cx));
    })
    .detach();
}

pub fn save_now(cx: &mut App) {
    let state = cx.global_mut::<AppState>();
    state.save_pending = false;
    if let Err(e) = state.store.save() {
        eprintln!("tern: could not save workspaces: {e}");
    }
}

/// Store a workspace's latest state. Returns whether anything changed.
pub fn put_workspace(ws: Workspace, cx: &mut App) {
    let changed = cx.global_mut::<AppState>().store.put(ws);
    if changed {
        schedule_save(cx);
        set_menus(cx);
    }
}

fn window_options(ws: Option<&Workspace>, cx: &App) -> WindowOptions {
    let bounds = ws
        .and_then(|w| w.bounds)
        .map(|b| Bounds::new(point(px(b.x), px(b.y)), size(px(b.width), px(b.height))))
        .filter(|b| cx.displays().iter().any(|d| d.bounds().intersects(b)))
        .unwrap_or_else(|| {
            let s = if ws.is_some() { size(px(1400.), px(880.)) } else { size(px(980.), px(680.)) };
            Bounds::centered(None, s, cx)
        });
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(ws.map(|w| w.name.clone()).unwrap_or_else(|| "Tern".into()).into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(13.))),
        }),
        app_owns_titlebar_drag: true,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.), px(400.))),
        ..Default::default()
    }
}

/// Show a workspace: focus its window if open, otherwise open one (closing `replace`, a welcome
/// window, so the workspace takes its place).
pub fn open_workspace(id: &str, replace: Option<AnyWindowHandle>, cx: &mut App) {
    if let Some((handle, _)) = cx.global::<AppState>().windows.iter().find(|(_, w)| w.as_deref() == Some(id)).cloned() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        return;
    }
    let Some(mut ws) = cx.global::<AppState>().store.get(id).cloned() else { return };
    ws.last_opened_at = now_ms();
    put_workspace(ws.clone(), cx);
    let options = window_options(Some(&ws), cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| WorkspaceView::new(ws, window, cx)));
    match opened {
        Ok((handle, view)) => {
            let state = cx.global_mut::<AppState>();
            state.windows.push((handle, Some(id.to_string())));
            state.views.push((handle, view.downgrade()));
            if let Some(old) = replace {
                close_window(old, cx);
            }
            cx.activate(true);
        }
        Err(e) => eprintln!("tern: could not open a window: {e}"),
    }
}

pub fn open_welcome(cx: &mut App) {
    let options = window_options(None, cx);
    if let Ok((handle, _)) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| WelcomeView::new(window, cx))) {
        cx.global_mut::<AppState>().windows.push((handle, None));
        cx.activate(true);
    }
}

pub fn close_window(handle: AnyWindowHandle, cx: &mut App) {
    forget_window(handle, cx);
    let _ = handle.update(cx, |_, window, _| window.remove_window());
}

pub fn forget_window(handle: AnyWindowHandle, cx: &mut App) {
    let state = cx.global_mut::<AppState>();
    state.windows.retain(|(h, _)| *h != handle);
    state.views.retain(|(h, _)| *h != handle);
}

/// Quit, asking first when any window has files with unsaved changes.
pub fn quit(cx: &mut App) {
    quit_then_open(None, cx);
}

/// Quit as `quit` does; once Tern has exited, open `app` (an updated Tern) if given.
pub fn quit_then_open(app: Option<PathBuf>, cx: &mut App) {
    let views = cx.global::<AppState>().views.clone();
    let mut unsaved = 0;
    let mut first = None;
    for (handle, view) in &views {
        if let Some(v) = view.upgrade() {
            let n = v.update(cx, |v, cx| {
                v.save_now(cx);
                v.unsaved_count(cx)
            });
            if n > 0 && first.is_none() {
                first = Some(*handle);
            }
            unsaved += n;
        }
    }
    let Some(handle) = first else {
        if let Some(app) = &app {
            crate::update::open_after_exit(app);
        }
        cx.quit();
        return;
    };
    let message = if unsaved == 1 { "A file has unsaved changes.".to_string() } else { format!("{unsaved} files have unsaved changes.") };
    let _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        let answer = window.prompt(PromptLevel::Warning, &message, Some("Quit anyway? Your changes will be lost."), &["Quit without saving", "Cancel"], cx);
        cx.spawn(async move |cx| {
            if answer.await == Ok(0) {
                if let Some(app) = &app {
                    crate::update::open_after_exit(app);
                }
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Ask for a folder and open it as a new workspace.
pub fn open_folder(replace: Option<AnyWindowHandle>, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open".into()) });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = picked.await else { return };
        let Some(folder) = paths.into_iter().next() else { return };
        let _ = cx.update(|cx| {
            let ws = Workspace::new(&folder);
            let id = ws.id.clone();
            put_workspace(ws, cx);
            open_workspace(&id, replace, cx);
        });
    })
    .detach();
}

/// Ask for a VS Code / Cursor `.code-workspace` file and open its folders as projects in a new workspace.
pub fn import_code_workspace(replace: Option<AnyWindowHandle>, cx: &mut App) {
    pick_code_workspace(replace, cx, move |ws, cx| {
        let id = ws.id.clone();
        put_workspace(ws, cx);
        open_workspace(&id, replace, cx);
    });
}

/// Ask for a `.code-workspace` file and hand its folders, as a workspace, to `then`; a file that
/// can't be read gets a warning on `window` (or the frontmost one).
pub fn pick_code_workspace(window: Option<AnyWindowHandle>, cx: &mut App, then: impl FnOnce(Workspace, &mut App) + 'static) {
    let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = picked.await else { return };
        let Some(file) = paths.into_iter().next() else { return };
        let _ = cx.update(|cx| match Workspace::from_code_workspace(&file) {
            Ok(ws) => then(ws, cx),
            Err(e) => {
                let Some(window) = window.or_else(|| cx.active_window()) else { return eprintln!("tern: could not import {}: {e}", file.display()) };
                let detail = format!("{}: {e}", file.display());
                let _ = window.update(cx, |_, window, cx| {
                    let _ = window.prompt(PromptLevel::Warning, "Could not import this workspace", Some(&detail), &["OK"], cx);
                });
            }
        });
    })
    .detach();
}

pub fn bind_keys(cx: &mut App) {
    let mut keys = vec![
        KeyBinding::new("cmd-t", NewTerminal, None),
        KeyBinding::new("cmd-shift-t", NewTerminalInFolder, None),
        KeyBinding::new("cmd-n", NewProject, None),
        KeyBinding::new("cmd-shift-n", NewWindow, None),
        KeyBinding::new("cmd-o", OpenFolder, None),
        KeyBinding::new("cmd-s", SaveFile, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        KeyBinding::new("cmd-b", ToggleFiles, None),
        KeyBinding::new("cmd-shift-g", ToggleGit, None),
        KeyBinding::new("cmd-j", FocusTerminal, None),
        KeyBinding::new("cmd-shift-]", NextTerminal, None),
        KeyBinding::new("cmd-shift-[", PrevTerminal, None),
        KeyBinding::new("cmd-=", FontBigger, None),
        KeyBinding::new("cmd-+", FontBigger, None),
        KeyBinding::new("cmd--", FontSmaller, None),
        KeyBinding::new("cmd-0", FontReset, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("escape", CloseSettings, Some("Settings")),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        // In a terminal, these act on the terminal rather than a text field.
        KeyBinding::new("cmd-c", Copy, Some("Terminal")),
        KeyBinding::new("cmd-v", Paste, Some("Terminal")),
        KeyBinding::new("cmd-a", SelectAll, Some("Terminal")),
        KeyBinding::new("cmd-k", ClearTerminal, Some("Terminal")),
        // The UI kit's root moves focus on Tab; in a terminal, Tab belongs to the shell (completion).
        KeyBinding::new("tab", NoAction, Some("Terminal")),
        KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
    ];
    for (i, key) in ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"].into_iter().enumerate() {
        keys.push(KeyBinding::new(key, SelectTerminal { index: i }, None));
    }
    cx.bind_keys(keys);
}

pub fn set_menus(cx: &mut App) {
    let recent: Vec<MenuItem> =
        cx.global::<AppState>().store.recent().into_iter().take(12).map(|w| MenuItem::action(w.name.clone(), OpenRecent { id: w.id.clone() })).collect();
    let recent = if recent.is_empty() { vec![MenuItem::action("No recent workspaces", NewWindow).disabled(true)] } else { recent };
    let file = &cx.global::<Settings>().file;
    let theme_item =
        |name: &str, value: &str, choice: ThemeChoice| MenuItem::action(name.to_string(), SetTheme { theme: value.into() }).checked(file.theme == choice);
    let themes = vec![
        theme_item("Dark", "dark", ThemeChoice::Dark),
        theme_item("Light", "light", ThemeChoice::Light),
        theme_item("Match system", "system", ThemeChoice::System),
    ];
    let list = &file.terminal_list;
    let detail_item = |name: &str, value: &str, on: bool| MenuItem::action(name.to_string(), ToggleListDetail { detail: value.into() }).checked(on);
    let details = vec![
        detail_item("Folder", "folder", list.show_folder),
        detail_item("Branch", "branch", list.show_branch),
        detail_item("Running program", "program", list.show_program),
    ];
    let layout_item =
        |name: &str, value: &str, layout: ListLayout| MenuItem::action(name.to_string(), SetListLayout { layout: value.into() }).checked(list.layout == layout);
    let layouts = vec![layout_item("List on the left", "list", ListLayout::List), layout_item("Tabs on top", "tabs", ListLayout::Tabs)];
    let view = vec![
        MenuItem::action("Files", ToggleFiles),
        MenuItem::action("Git status", ToggleGit),
        MenuItem::separator(),
        MenuItem::action("Focus terminal", FocusTerminal),
        MenuItem::action("Clear terminal", ClearTerminal),
        MenuItem::action("Next terminal", NextTerminal),
        MenuItem::action("Previous terminal", PrevTerminal),
        MenuItem::separator(),
        MenuItem::action("Bigger text", FontBigger),
        MenuItem::action("Smaller text", FontSmaller),
        MenuItem::action("Default text size", FontReset),
        MenuItem::separator(),
        MenuItem::submenu(Menu::new("Theme").items(themes)),
        MenuItem::submenu(Menu::new("Show terminals as").items(layouts)),
        MenuItem::submenu(Menu::new("Terminal list shows").items(details)),
    ];
    cx.set_menus([
        Menu::new("Tern").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Tern", Hide),
            MenuItem::action("Hide others", HideOthers),
            MenuItem::action("Show all", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Tern", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New terminal", NewTerminal),
            MenuItem::action("New terminal in folder…", NewTerminalInFolder),
            MenuItem::action("New project…", NewProject),
            MenuItem::separator(),
            MenuItem::action("New window", NewWindow),
            MenuItem::action("Open folder…", OpenFolder),
            MenuItem::action("Import VS Code / Cursor workspace…", ImportCodeWorkspace),
            MenuItem::submenu(Menu::new("Open recent").items(recent)),
            MenuItem::separator(),
            MenuItem::action("Save file", SaveFile),
            MenuItem::action("Rename workspace…", RenameWorkspace),
            MenuItem::separator(),
            MenuItem::action("Close tab", CloseTab),
            MenuItem::action("Close window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::action("Undo", Undo),
            MenuItem::action("Redo", Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select all", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items(view),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom)]),
    ]);
}

pub fn register_global_actions(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &NewWindow, cx| open_welcome(cx));
    cx.on_action(|_: &OpenFolder, cx| open_folder(None, cx));
    // A workspace window adds the imported projects to itself; anywhere else they open in a new window.
    cx.on_action(|_: &ImportCodeWorkspace, cx| import_code_workspace(None, cx));
    // A workspace window adds the project to itself; anywhere else it opens in a new window.
    cx.on_action(|_: &NewProject, cx| open_folder(None, cx));
    cx.on_action(|a: &OpenRecent, cx| open_workspace(&a.id, None, cx));
    cx.on_action(|_: &OpenSettings, cx| open_settings(cx));
    cx.on_action(|_: &CheckForUpdates, cx| check_for_updates(cx));
    cx.on_action(|a: &SetTheme, cx| set_theme(&a.theme, cx));
    cx.on_action(|a: &ToggleListDetail, cx| toggle_list_detail(&a.detail, cx));
    cx.on_action(|a: &SetListLayout, cx| set_list_layout(&a.layout, cx));
}

/// Check for a new version now, and show the Settings page's Updates section, which says how it went.
pub fn check_for_updates(cx: &mut App) {
    crate::update::check(true, cx);
    open_settings_section(Some(crate::settings_page::Section::Updates), cx);
}

/// Show the Settings page in the frontmost workspace (any workspace's if a welcome window is in
/// front), or open settings.json in the system's app for it when no workspace is open.
pub fn open_settings(cx: &mut App) {
    open_settings_section(None, cx);
}

fn open_settings_section(section: Option<crate::settings_page::Section>, cx: &mut App) {
    let views = cx.global::<AppState>().views.clone();
    let active = cx.active_window();
    let target = views.iter().find(|(h, _)| Some(*h) == active).or(views.first()).and_then(|(h, v)| v.upgrade().map(|v| (*h, v)));
    match target {
        // Deferred: a menu click runs inside that window's update, which cannot be re-entered.
        Some((handle, view)) => cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                view.update(cx, |v, cx| {
                    v.open_settings_page(window, cx);
                    if let Some(section) = section {
                        v.show_settings_section(section, cx);
                    }
                });
            });
        }),
        None => {
            let path = settings::ensure_file(cx);
            cx.open_with_system(&path)
        }
    }
}

pub fn set_theme(name: &str, cx: &mut App) {
    let choice = match name {
        "light" => ThemeChoice::Light,
        "system" => ThemeChoice::System,
        _ => ThemeChoice::Dark,
    };
    settings::update(cx, |f| f.theme = choice);
}

pub fn toggle_list_detail(detail: &str, cx: &mut App) {
    settings::update(cx, |f| {
        let l = &mut f.terminal_list;
        match detail {
            "folder" => l.show_folder = !l.show_folder,
            "branch" => l.show_branch = !l.show_branch,
            "program" => l.show_program = !l.show_program,
            _ => {}
        }
    });
}

pub fn set_list_layout(name: &str, cx: &mut App) {
    let layout = if name == "tabs" { ListLayout::Tabs } else { ListLayout::List };
    settings::update(cx, |f| f.terminal_list.layout = layout);
}
