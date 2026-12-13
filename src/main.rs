//! Tern: a terminal-first workspace. Terminals with saved folders, a file browser, git status
//! and an editor, in one small native app.

mod actions;
mod app;
mod arrange;
mod branches;
mod control;
mod editor;
mod explorer;
mod format;
mod git;
mod gitpanel;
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
mod theme;
mod ui;
mod update;
mod watch;
mod welcome;
mod workspace;

pub use app::ClearTerminal;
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
        Layers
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
    let application = gpui_kit::application().with_assets(Assets);
    // Clicking the Dock icon with no windows open shows the welcome screen.
    application.on_reopen(|cx| {
        if cx.windows().is_empty() {
            app::open_welcome(cx);
        }
    });
    application.run(|cx: &mut App| {
        gpui_kit::init(cx);
        settings::init(cx);
        cx.set_global(app::AppState::new());
        update::init(cx);
        app::bind_keys(cx);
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
        if reopen.is_empty() {
            app::open_welcome(cx);
        } else {
            for id in reopen {
                app::open_workspace(&id, None, cx);
            }
        }
        cx.activate(true);
    });
}
