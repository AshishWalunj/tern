//! Tern: a terminal-first workspace. Terminals with saved folders, a file browser, git status
//! and an editor, in one small native app.

mod actions;
mod app;
mod arrange;
mod bindings;
mod bindings_page;
mod branches;
mod browser;
mod conflict;
mod control;
mod definition;
mod editor;
mod explorer;
mod format;
mod git;
mod gitpanel;
mod markdown;
mod palette;
mod paths;
mod procinfo;
mod remote;
mod repos;
mod search;
mod settings;
mod settings_page;
mod store;
mod terminal;
mod tether;
mod theme;
mod ui;
mod update;
mod voice;
mod watch;
mod welcome;
mod workspace;

pub use app::ClearTerminal;
use futures::StreamExt;
use futures::channel::mpsc;
use gpui_kit::*;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        GitBranch,
        FolderPlus,
        FilePlus,
        FilePenLine,
        ChevronsDownUp,
        Terminal,
        List,
        ListTree,
        CloudUpload,
        Monitor,
        FolderGit2,
        CircleArrowUp,
        Download,
        RefreshCw,
        ScreenShare,
        WandSparkles,
        Clock,
        Keyboard,
        RotateCcw,
        Layers,
        CornerDownRight,
        Mic,
        Volume2,
        Pause
    ]
);

/// The component library's icons plus the few extra ones Tern uses.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(ExtraIcons.list(path)?);
        all.sort();
        all.dedup();
        Ok(all)
    }
}

fn main() {
    // The app's Info.plist (scripts/bundle.sh) sets this for Tern alone; programs in its terminals would get it too.
    // SAFETY: nothing else runs yet that could be reading the environment.
    unsafe { std::env::remove_var("MallocLargeCache") };
    // Started by Tern itself, to read a Markdown file apart from it.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == markdown::READ) {
        return markdown::read_here();
    }
    let application = gpui_kit::application().with_assets(Assets);
    // Clicking the Dock icon with no windows open shows the welcome screen.
    application.on_reopen(|cx| {
        if cx.windows().is_empty() {
            app::open_welcome(cx);
        }
    });
    // What is dropped on the Dock icon or opened with Tern in Finder. This callback has no app to work
    // with, and when that is what starts Tern it runs before the one below.
    let (hand_over, mut opened) = mpsc::unbounded();
    application.on_open_urls(move |urls| {
        let _ = hand_over.unbounded_send(urls);
    });
    application.run(|cx: &mut App| {
        gpui_kit::init(cx);
        settings::init(cx);
        cx.set_global(app::AppState::new());
        update::init(cx);
        tether::init(cx);
        bindings::init(cx);
        app::register_global_actions(cx);
        app::set_menus(cx);
        control::start(cx);

        // Remember which workspaces were open, so they come back next time.
        cx.on_app_quit(|cx| {
            let open: Vec<String> = cx.global::<app::AppState>().windows.iter().filter_map(|(_, id)| id.clone()).collect();
            cx.global_mut::<app::AppState>().store.state.open_windows = open;
            app::save_now(cx);
            async {}
        })
        .detach();

        let reopen = if std::env::var_os("TERN_FRESH").is_some() { vec![] } else { cx.global::<app::AppState>().store.state.open_windows.clone() };
        for id in reopen {
            app::open_workspace(&id, None, cx);
        }
        // What Tern was started with: after the windows that come back, and instead of the welcome window.
        if let Ok(urls) = opened.try_recv() {
            app::open_urls(&urls, cx);
        }
        if cx.global::<app::AppState>().windows.is_empty() {
            app::open_welcome(cx);
        }
        app::activate(cx);
        cx.spawn(async move |cx| {
            while let Some(urls) = opened.next().await {
                cx.update(|cx| app::open_urls(&urls, cx));
            }
        })
        .detach();
    });
}
