//! Shown in a window with no workspace: open a folder, or reopen a recent workspace.

use gpui_kit::component::TitleBar;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{self, AppState, Minimize, Zoom};
use crate::paths;
use crate::store::{now_ms, time_ago};
use crate::theme::{self, c};
use crate::ui;

pub struct WelcomeView {
    focus: FocusHandle,
}

impl WelcomeView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // The list shows which workspaces are open elsewhere; keep it current. A settings.json
        // edited elsewhere is picked up when the window comes forward.
        cx.observe_window_activation(window, |_, _, cx| {
            crate::settings::check_file(cx);
            cx.notify()
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| crate::settings::appearance_changed(cx)).detach();
        WelcomeView { focus }
    }

    fn this_window(window: &Window) -> AnyWindowHandle {
        window.window_handle()
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // No project here: the theme's own accent (another window may have drawn with its project's).
        crate::theme::set_accent(None);
        let me = Self::this_window(window);
        let state = cx.global::<AppState>();
        let open_ids: Vec<String> = state.windows.iter().filter_map(|(_, id)| id.clone()).collect();
        let recent = state.store.recent();
        let home = paths::home();
        let now = now_ms();

        let rows = recent.iter().map(|w| {
            let is_open = open_ids.contains(&w.id);
            let mut folders: Vec<_> = vec![];
            for t in &w.terminals {
                if !folders.contains(&t.project) {
                    folders.push(t.project.clone());
                }
            }
            if folders.is_empty() && !w.folder.as_os_str().is_empty() {
                folders.push(w.folder.clone());
            }
            let count = match w.terminals.len() {
                0 => "no terminals open".to_string(),
                1 => "1 terminal".to_string(),
                n => format!("{n} terminals"),
            };
            let when = if is_open { "Open in another window".to_string() } else { time_ago(w.last_opened_at, now) };
            let id = w.id.clone();
            let id_remove = w.id.clone();
            let more = folders.len().saturating_sub(4);
            div()
                .id(SharedString::from(format!("recent-{}", w.id)))
                .group("recent")
                .relative()
                .border_t_1()
                .border_color(c(theme::LINE))
                .px(px(10.))
                .py(px(14.))
                .pr(px(44.))
                .hover(|s| s.bg(c(theme::HOVER)))
                .on_click(move |_, _, cx| app::open_workspace(&id, Some(me), cx))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(w.name.clone()))
                        .child(div().text_size(px(12.)).text_color(c(theme::FAINT)).child(count))
                        .child(div().ml_auto().text_size(px(12.)).text_color(c(theme::MUTED)).child(when)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .mt(px(8.))
                        .children(folders.iter().take(4).map(|f| {
                            div()
                                .px(px(8.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(c(theme::SURFACE))
                                .border_1()
                                .border_color(c(theme::LINE))
                                .text_size(px(12.))
                                .text_color(c(theme::MUTED))
                                .child(paths::abbreviate(f, &home, 2))
                        }))
                        .when(more > 0, |d| d.child(div().text_size(px(12.)).text_color(c(theme::FAINT)).child(format!("and {more} more")))),
                )
                .when(!is_open, |d| {
                    d.child(div().absolute().top(px(12.)).right(px(6.)).invisible().group_hover("recent", |s| s.visible()).child(
                        ui::icon_button(SharedString::from(format!("remove-{}", w.id)), "icons/close.svg", "Remove from recent").on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            cx.global_mut::<AppState>().store.remove(&id_remove);
                            app::schedule_save(cx);
                            app::set_menus(cx);
                            cx.refresh_windows();
                        }),
                    ))
                })
        });

        let list = if recent.is_empty() {
            div()
                .mt(px(40.))
                .max_w(px(460.))
                .text_color(c(theme::FAINT))
                .child("Workspaces you open show up here, with every terminal and the folder it was in.")
                .into_any_element()
        } else {
            div()
                .mt(px(44.))
                .flex()
                .flex_col()
                .child(div().mb(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::MUTED)).child("Recent"))
                .children(rows)
                .child(div().border_t_1().border_color(c(theme::LINE)))
                .into_any_element()
        };

        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(c(theme::BG))
            .text_color(c(theme::TEXT))
            .text_size(px(13.))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            .on_action(cx.listener(move |_, _: &app::NewTerminal, _, cx| app::open_folder(Some(me), cx)))
            .on_action(cx.listener(move |_, _: &app::CloseTab, _, cx| app::close_window(me, cx)))
            .on_action(cx.listener(move |_, _: &app::CloseWindow, _, cx| app::close_window(me, cx)))
            .child(TitleBar::new().bg(c(theme::BG)).border_b_0())
            .child(
                div().id("welcome-scroll").flex_1().overflow_y_scroll().child(
                    div()
                        .w(px(640.))
                        .max_w_full()
                        .mx_auto()
                        .mt(px(48.))
                        .px(px(32.))
                        .pb(px(56.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .font_family(cx.global::<crate::settings::Settings>().mono_family.clone())
                                .text_size(px(46.))
                                .font_weight(FontWeight::BOLD)
                                .child("tern")
                                .child(div().w(px(26.)).h(px(42.)).ml(px(3.)).bg(c(theme::AMBER))),
                        )
                        .child(
                            div()
                                .mt(px(14.))
                                .mb(px(26.))
                                .max_w(px(460.))
                                .text_size(px(15.))
                                .line_height(px(23.))
                                .text_color(c(theme::MUTED))
                                .child("Your terminals, saved with their folders. Open a folder, bring over a .code-workspace from VS Code or Cursor, or pick up where you left off."),
                        )
                        .child(
                            div().flex().child(
                                div()
                                    .id("open-folder")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .w_auto()
                                    .flex_none()
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(px(7.))
                                    .bg(c(theme::AMBER))
                                    .text_color(c(theme::ON_AMBER))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .hover(|s| s.bg(c(theme::AMBER_HOVER)))
                                    .on_click(move |_, _, cx| app::open_folder(Some(me), cx))
                                    .child(ui::icon("icons/folder-open.svg", 16.).text_color(c(theme::ON_AMBER)))
                                    .child("Open folder")
                                    .child(div().px(px(5.)).rounded(px(4.)).bg(theme::hexa(0x000000, 0.16)).text_size(px(11.)).child("⌘O")),
                            )
                            .child(
                                div()
                                    .id("import-code-workspace")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .flex_none()
                                    .ml(px(10.))
                                    .px(px(14.))
                                    .py(px(8.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(c(theme::LINE))
                                    .bg(c(theme::SURFACE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .hover(|s| s.bg(c(theme::HOVER)))
                                    .on_click(move |_, _, cx| app::import_code_workspace(Some(me), cx))
                                    .child(ui::icon("icons/folder-open.svg", 16.).text_color(c(theme::MUTED)))
                                    .child("Import VS Code / Cursor workspace"),
                            ),
                        )
                        .child(list),
                ),
            )
    }
}
