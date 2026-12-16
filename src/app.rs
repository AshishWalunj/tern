//! App-wide state: saved workspaces, which window shows which workspace, menus and shortcuts.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::paths;
use crate::settings::{self, ProjectList, Settings, ThemeChoice};
use crate::store::{Put, Store, Workspace, now_ms};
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
        cx.update(save_now);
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

/// How many workspaces File → Open recent lists.
const RECENT_IN_MENU: usize = 12;

/// Store a workspace's latest state, and save it shortly if anything changed.
pub fn put_workspace(ws: Workspace, cx: &mut App) {
    let put = cx.global_mut::<AppState>().store.put(ws);
    if put != Put::Unchanged {
        schedule_save(cx);
    }
    // The menu bar shows the recent workspaces and nothing else of a workspace. Rebuilding it takes
    // milliseconds (macOS rebuilds its own items too), and a workspace changes on every switch of
    // terminal and every finished command: it is rebuilt only when that list changes.
    if put == Put::Relisted {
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

/// The workspace window in front, whatever else is before it. macOS leaves minimized windows out of
/// its list; when there are only those, any of them.
fn front_workspace(cx: &App) -> Option<(AnyWindowHandle, Entity<WorkspaceView>)> {
    let views = &cx.global::<AppState>().views;
    let stack = cx.window_stack().unwrap_or_default();
    let (handle, view) = stack.iter().find_map(|w| views.iter().find(|(h, _)| h == w)).or(views.first())?;
    Some((*handle, view.upgrade()?))
}

/// Open what macOS hands Tern: files and folders dropped on its Dock icon, opened with Finder's Open
/// With or `open -a Tern`. They go to the workspace in front. With none open, the first folder opens as
/// one, or else the project the first file is in, in place of the welcome window if that is showing.
pub fn open_urls(urls: &[String], cx: &mut App) {
    let dropped: Vec<PathBuf> = urls.iter().filter_map(|u| paths::from_url(u)).filter(|p| p.exists()).collect();
    let Some(first) = dropped.first() else { return };
    if front_workspace(cx).is_none() {
        let Some(folder) = dropped.iter().find(|p| p.is_dir()).map(PathBuf::as_path).or_else(|| paths::project_of(first)) else { return };
        let state = cx.global::<AppState>();
        let welcome = state.windows.iter().find(|(_, id)| id.is_none()).map(|(h, _)| *h);
        let ws = state.store.with_folder(folder).cloned().unwrap_or_else(|| Workspace::new(folder));
        let id = ws.id.clone();
        put_workspace(ws, cx);
        open_workspace(&id, welcome, cx);
    }
    let Some((handle, view)) = front_workspace(cx) else { return };
    let _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        view.update(cx, |v, cx| v.open_dropped(&dropped, window, cx));
    });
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
    // Deferred: a click or key in the window itself (a recent workspace on the welcome screen, ⌘W,
    // ⇧⌘W, the menu) runs inside that window's update, which cannot be re-entered: it would stay open.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    });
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
    // Deferred: ⌘Q, the menu and a click on Restart run inside a window's update, and that window
    // cannot be updated again until they are handled, so the question would never show.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            window.activate_window();
            let answer = window.prompt(PromptLevel::Warning, &message, Some("Quit anyway? Your changes will be lost."), &["Quit without saving", "Cancel"], cx);
            cx.spawn(async move |cx| {
                if answer.await == Ok(0) {
                    if let Some(app) = &app {
                        crate::update::open_after_exit(app);
                    }
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    });
}

/// Ask for a folder and open it as a new workspace.
pub fn open_folder(replace: Option<AnyWindowHandle>, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open".into()) });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = picked.await else { return };
        let Some(folder) = paths.into_iter().next() else { return };
        cx.update(|cx| {
            let ws = Workspace::new(&folder);
            let id = ws.id.clone();
            put_workspace(ws, cx);
            open_workspace(&id, replace, cx);
        });
    })
    .detach();
}

pub fn bind_keys(cx: &mut App) {
    let mut keys = vec![
        KeyBinding::new("cmd-t", NewTerminal, None),
        KeyBinding::new("cmd-shift-t", NewTerminalInFolder, None),
        KeyBinding::new("cmd-n", NewProject, None),
        KeyBinding::new("cmd-alt-n", NewTextFile, None),
        KeyBinding::new("cmd-shift-n", NewWindow, None),
        KeyBinding::new("cmd-o", OpenFolder, None),
        KeyBinding::new("cmd-s", SaveFile, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        KeyBinding::new("cmd-b", ToggleFiles, None),
        KeyBinding::new("ctrl-cmd-s", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-g", ToggleGit, None),
        KeyBinding::new("cmd-j", FocusTerminal, None),
        KeyBinding::new("cmd-shift-]", NextTerminal, None),
        KeyBinding::new("cmd-shift-[", PrevTerminal, None),
        KeyBinding::new("cmd-shift-p", CommandPalette, None),
        KeyBinding::new("cmd-p", QuickOpen, None),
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
    // ⌘1…⌘9: projects, in the order of their list; ⌥⌘1…⌥⌘9: the shown project's tabs.
    let projects = ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"];
    let tabs = ["cmd-alt-1", "cmd-alt-2", "cmd-alt-3", "cmd-alt-4", "cmd-alt-5", "cmd-alt-6", "cmd-alt-7", "cmd-alt-8", "cmd-alt-9"];
    for (i, (project, tab)) in projects.into_iter().zip(tabs).enumerate() {
        keys.push(KeyBinding::new(project, SelectProject { index: i }, None));
        keys.push(KeyBinding::new(tab, SelectTerminal { index: i }, None));
    }
    cx.bind_keys(keys);
}

pub fn set_menus(cx: &mut App) {
    let recent: Vec<MenuItem> =
        cx.global::<AppState>().store.recent_names(RECENT_IN_MENU).into_iter().map(|(id, name)| MenuItem::action(name, OpenRecent { id })).collect();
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
    let place_item =
        |name: &str, value: &str, at: ProjectList| MenuItem::action(name.to_string(), SetProjectList { at: value.into() }).checked(list.projects == at);
    let places = vec![place_item("On the left", "left", ProjectList::Left), place_item("On top", "top", ProjectList::Top)];
    let view = vec![
        MenuItem::action("Command palette…", CommandPalette),
        MenuItem::action("Go to file or terminal…", QuickOpen),
        MenuItem::separator(),
        MenuItem::action("Sidebar", ToggleSidebar),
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
        MenuItem::submenu(Menu::new("Show projects").items(places)),
        MenuItem::submenu(Menu::new("Each project shows").items(details)),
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
            MenuItem::action("New text file", NewTextFile),
            MenuItem::separator(),
            MenuItem::action("New window", NewWindow),
            MenuItem::action("Open folder…", OpenFolder),
            MenuItem::submenu(Menu::new("Open recent").items(recent)),
            MenuItem::separator(),
            MenuItem::action("Save file", SaveFile),
            MenuItem::action("Format document", FormatDocument),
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
    // A workspace window adds the project to itself; anywhere else it opens in a new window.
    cx.on_action(|_: &NewProject, cx| open_folder(None, cx));
    cx.on_action(|a: &OpenRecent, cx| open_workspace(&a.id, None, cx));
    cx.on_action(|_: &OpenSettings, cx| open_settings(cx));
    cx.on_action(|_: &CheckForUpdates, cx| check_for_updates(cx));
    cx.on_action(|a: &SetTheme, cx| set_theme(&a.theme, cx));
    cx.on_action(|a: &ToggleListDetail, cx| toggle_list_detail(&a.detail, cx));
    cx.on_action(|a: &SetProjectList, cx| set_project_list(&a.at, cx));
}

/// Check for a new version now, and show the Settings page's Updates section, which says how it went.
pub fn check_for_updates(cx: &mut App) {
    crate::update::check(true, cx);
    open_settings_section(Some(crate::settings_page::Section::Updates), cx);
}

/// Show the Settings page in the frontmost workspace (behind a welcome window, if one is in front),
/// or open settings.json in the system's app for it when no workspace is open.
pub fn open_settings(cx: &mut App) {
    open_settings_section(None, cx);
}

fn open_settings_section(section: Option<crate::settings_page::Section>, cx: &mut App) {
    match front_workspace(cx) {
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

pub fn set_project_list(at: &str, cx: &mut App) {
    let at = if at == "top" { ProjectList::Top } else { ProjectList::Left };
    settings::update(cx, |f| f.terminal_list.projects = at);
}

/// Sections open as workspaces, or are only headings. Each window follows (WorkspaceView watches
/// the settings).
pub fn set_workspaces(on: bool, cx: &mut App) {
    settings::update(cx, |f| f.terminal_list.workspaces = on);
}

pub fn set_workspace_new_terminal(which: &str, cx: &mut App) {
    let which = if which == "ask" { settings::NewTerminalIn::Ask } else { settings::NewTerminalIn::Tab };
    settings::update(cx, |f| f.terminal_list.workspace_new_terminal = which);
}
