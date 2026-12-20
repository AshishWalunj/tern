//! What the Git panel shows: a project's repository, or each of a workspace's, one block under
//! another (see GitPanel's block): its name, branch, pull and push, commit box and changes. A block's
//! History button shows that repository on its own, as a project's Git panel is, until "All
//! repositories" goes back. Each repository keeps its own panel (its commit message, its folded
//! state) while the workspace has it.

use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::git::FileStatus;
use crate::gitpanel::{GitPanel, GitPanelEvent, Tab};
use crate::paths;
use crate::theme::{self, c};
use crate::ui::{self, icon_button};

pub struct Repos {
    /// One panel per repository, in the workspace's order; a project has one.
    panels: Vec<(Entity<GitPanel>, Subscription)>,
    /// The active terminal's project: the title bar's branch button is its branch.
    primary: Option<PathBuf>,
    /// A workspace's name: its repositories are drawn as blocks. None: a project's one panel.
    workspace: Option<String>,
    /// The repository shown on its own (from its block's History button).
    alone: Option<PathBuf>,
    tree: bool,
    /// The Git panel is on screen.
    visible: bool,
}

impl EventEmitter<GitPanelEvent> for Repos {}

impl Repos {
    pub fn new(tree: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut repos = Repos { panels: vec![], primary: None, workspace: None, alone: None, tree, visible: false };
        // A project's pane has its panel from the start, as before workspaces.
        let first = repos.make_panel(window, cx);
        repos.panels.push(first);
        repos
    }

    fn make_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> (Entity<GitPanel>, Subscription) {
        let panel = cx.new(|cx| GitPanel::new(self.tree, window, cx));
        let sub = cx.subscribe(&panel, |this, panel, e: &GitPanelEvent, cx| this.on_panel(panel, e, cx));
        (panel, sub)
    }

    /// Show `roots`: a project's folder, or with `workspace` named, each of a workspace's projects'.
    /// `primary` is the active terminal's. A repository already shown keeps its panel.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, primary: PathBuf, workspace: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let blocks = workspace.is_some();
        let mut old = std::mem::take(&mut self.panels);
        for root in &roots {
            let kept = old.iter().position(|(p, _)| p.read(cx).root() == Some(root));
            let entry = match kept {
                Some(i) => old.remove(i),
                // A project's one panel follows its project to another folder.
                None if !blocks && !old.is_empty() => old.remove(0),
                None => self.make_panel(window, cx),
            };
            let root = root.clone();
            entry.0.update(cx, |p, cx| {
                p.set_root(root, cx);
                p.set_block(blocks, cx);
            });
            self.panels.push(entry);
        }
        self.primary = Some(primary);
        self.workspace = workspace;
        if !blocks || self.alone.as_ref().is_some_and(|a| !roots.contains(a)) {
            self.alone = None;
        }
        if let Some(alone) = self.alone.clone() {
            self.with_panel(&alone, cx, |p, cx| p.set_block(false, cx));
        }
        self.sync_visible(cx);
        // The badge counts the repositories shown now.
        cx.emit(GitPanelEvent::Count(self.count(cx)));
        cx.notify();
    }

    /// The branch the title bar shows, as last read: the active terminal's repository's.
    pub fn title_head(&self, cx: &App) -> Option<String> {
        self.head_label(self.primary_panel(cx)?.read(cx).head())
    }

    fn panel_of(&self, root: &Path, cx: &App) -> Option<Entity<GitPanel>> {
        self.panels.iter().map(|(p, _)| p).find(|p| p.read(cx).root().map(PathBuf::as_path) == Some(root)).cloned()
    }

    fn with_panel(&self, root: &Path, cx: &mut Context<Self>, f: impl FnOnce(&mut GitPanel, &mut Context<GitPanel>)) {
        if let Some(p) = self.panel_of(root, cx) {
            p.update(cx, f);
        }
    }

    /// The active terminal's repository's panel (a project's one panel).
    fn primary_panel(&self, cx: &App) -> Option<Entity<GitPanel>> {
        self.primary.as_ref().and_then(|r| self.panel_of(r, cx)).or_else(|| self.panels.first().map(|(p, _)| p.clone()))
    }

    /// The branch as the title bar shows it: in a workspace, after the repository's name, as the
    /// button switches that repository's branch.
    fn head_label(&self, head: Option<String>) -> Option<String> {
        let head = head?;
        match (&self.workspace, &self.primary) {
            (Some(_), Some(root)) => Some(format!("{} / {head}", paths::file_name(root))),
            _ => Some(head),
        }
    }

    fn on_panel(&mut self, panel: Entity<GitPanel>, e: &GitPanelEvent, cx: &mut Context<Self>) {
        match e {
            GitPanelEvent::Count(_) => cx.emit(GitPanelEvent::Count(self.count(cx))),
            GitPanelEvent::Head(head) => {
                if self.primary_panel(cx).as_ref() == Some(&panel) {
                    let label = self.head_label(head.clone());
                    cx.emit(GitPanelEvent::Head(label));
                }
            }
            GitPanelEvent::ShowAlone => {
                let root = panel.read(cx).root().cloned();
                self.show_alone(root, cx);
            }
            GitPanelEvent::TreeView(tree) => {
                self.tree = *tree;
                cx.emit(GitPanelEvent::TreeView(*tree));
            }
            GitPanelEvent::OpenDiff { root, file, base } => cx.emit(GitPanelEvent::OpenDiff { root: root.clone(), file: file.clone(), base: *base }),
            GitPanelEvent::OpenFile(p) => cx.emit(GitPanelEvent::OpenFile(p.clone())),
            GitPanelEvent::Changed => cx.emit(GitPanelEvent::Changed),
            GitPanelEvent::OpenConflict { root, file } => cx.emit(GitPanelEvent::OpenConflict { root: root.clone(), file: file.clone() }),
            GitPanelEvent::OpenCommitDiff { root, commit, file } => {
                cx.emit(GitPanelEvent::OpenCommitDiff { root: root.clone(), commit: commit.clone(), file: file.clone() })
            }
        }
    }

    /// Show one repository on its own, at its history, or (None) every repository again.
    fn show_alone(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.workspace.is_none() {
            return;
        }
        if let Some(old) = self.alone.take() {
            self.with_panel(&old, cx, |p, cx| p.set_block(true, cx));
        }
        if let Some(root) = root.filter(|r| self.panel_of(r, cx).is_some()) {
            self.with_panel(&root, cx, |p, cx| {
                p.set_block(false, cx);
                p.set_tab(Tab::History, cx);
            });
            self.alone = Some(root);
        }
        self.sync_visible(cx);
        cx.notify();
    }

    /// Only the panel drawn whole reads its history: a project's, or the repository shown alone.
    fn sync_visible(&self, cx: &mut Context<Self>) {
        let blocks = self.workspace.is_some();
        for (p, _) in &self.panels {
            let whole = !blocks || (self.alone.is_some() && p.read(cx).root() == self.alone.as_ref());
            let visible = self.visible && whole;
            p.update(cx, |p, cx| p.set_visible(visible, cx));
        }
    }

    /// The Git panel was shown or hidden.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.sync_visible(cx);
    }

    /// Changed files in every repository, once a status has been read; None outside any.
    pub fn count(&self, cx: &App) -> Option<usize> {
        self.panels.iter().filter_map(|(p, _)| p.read(cx).count()).reduce(|a, b| a + b)
    }

    /// Reads every repository's status again (and the history on screen).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        for (p, _) in &self.panels {
            p.update(cx, |p, cx| p.refresh(cx));
        }
    }

    /// The header's Refresh button: every repository fetches too, at once.
    fn refresh_and_fetch(&mut self, cx: &mut Context<Self>) {
        for (p, _) in &self.panels {
            p.update(cx, |p, cx| p.refresh_and_fetch(cx));
        }
    }

    /// Reads again the repositories in `top`, the repository the watcher saw change (all of them if
    /// none is in it: a folder reached through a link). `history` as in GitPanel::refresh_with.
    pub fn refresh_in(&mut self, top: &Path, history: bool, cx: &mut Context<Self>) {
        let inside: Vec<Entity<GitPanel>> =
            self.panels.iter().map(|(p, _)| p).filter(|p| p.read(cx).root().is_some_and(|r| r.starts_with(top))).cloned().collect();
        let which = if inside.is_empty() { self.panels.iter().map(|(p, _)| p.clone()).collect() } else { inside };
        for p in which {
            p.update(cx, |p, cx| p.refresh_with(history, cx));
        }
    }

    /// List or tree, as another project's panel was just set to.
    pub fn follow_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.tree = tree;
        for (p, _) in &self.panels {
            p.update(cx, |p, cx| p.follow_tree(tree, cx));
        }
        cx.notify();
    }

    fn set_tree(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.follow_tree(tree, cx);
        cx.emit(GitPanelEvent::TreeView(tree));
    }

    /// A changed file of the active terminal's repository, else of any (for tests and `git_open`).
    pub fn find(&self, path: &str, cx: &App) -> Option<(PathBuf, FileStatus)> {
        let primary = self.primary_panel(cx);
        primary.iter().chain(self.panels.iter().map(|(p, _)| p)).find_map(|p| p.read(cx).find(path))
    }

    // ---------- tests ----------

    /// The active terminal's repository's panel, or the `repo`th one, for tests.
    pub fn test_panel(&self, repo: Option<usize>, cx: &App) -> Option<Entity<GitPanel>> {
        match repo {
            Some(i) => self.panels.get(i).map(|(p, _)| p.clone()),
            None => self.primary_panel(cx),
        }
    }

    /// Each repository: its name, branch, changed files, whether its block is folded, and its commit
    /// box's state with the commits to pull and to push.
    pub fn test_state(&self, cx: &App) -> serde_json::Value {
        let repos: Vec<serde_json::Value> = self
            .panels
            .iter()
            .map(|(p, _)| {
                let p = p.read(cx);
                serde_json::json!({
                    "name": p.root().map(|r| paths::file_name(r)), "head": p.head(), "count": p.count(), "folded": p.is_folded(), "rows": p.test_rows(),
                    "info": p.test_info(cx),
                })
            })
            .collect();
        serde_json::json!({
            "workspace": self.workspace, "repos": repos,
            "alone": self.alone.as_ref().map(|r| paths::file_name(r)),
        })
    }

    /// "fold" (the `repo`th block), "alone" (show the `repo`th alone; no repo: all again), "refresh_all"
    /// (the header's Refresh: every repository fetches), or one of
    /// GitPanel::test_op's on the `repo`th panel (the active terminal's with none).
    pub fn test_op(&mut self, repo: Option<usize>, op: &str, arg: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.test_panel(repo, cx);
        match op {
            "fold" => {
                if let Some(p) = panel {
                    p.update(cx, |p, cx| p.toggle_fold(cx));
                }
            }
            "alone" => {
                let root = repo.and(panel).and_then(|p| p.read(cx).root().cloned());
                self.show_alone(root, cx);
            }
            "refresh_all" => self.refresh_and_fetch(cx),
            _ => {
                if let Some(p) = panel {
                    p.update(cx, |p, cx| p.test_op(op, arg, window, cx));
                }
            }
        }
    }
}

impl Render for Repos {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(name) = self.workspace.clone() else {
            // A project's panel, as it always was.
            return match self.panels.first() {
                Some((p, _)) => p.clone().into_any_element(),
                None => div().into_any_element(),
            };
        };
        if let Some((root, alone)) = self.alone.clone().and_then(|r| self.panel_of(&r, cx).map(|p| (r, p))) {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("repos-back")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(30.))
                        .px(px(10.))
                        .border_b_1()
                        .border_color(c(theme::LINE))
                        .text_size(px(12.))
                        .text_color(c(theme::MUTED))
                        .hover(|s| s.bg(c(theme::HOVER)).text_color(c(theme::TEXT)))
                        .on_click(cx.listener(|this, _, _, cx| this.show_alone(None, cx)))
                        .child(ui::icon("icons/chevron-left.svg", 13.))
                        .child(div().flex_none().child("All repositories"))
                        // Which repository this is: the panel below names only its branch.
                        .child(
                            div().ml_auto().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT)).child(paths::file_name(&root)),
                        ),
                )
                .child(div().flex_1().min_h_0().child(alone))
                .into_any_element();
        }
        let tree = self.tree;
        let n = self.panels.len();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::panel_header(
                div().min_w_0().flex().items_center().gap(px(7.)).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name)).child(
                    div().flex_none().text_size(px(11.5)).text_color(c(theme::FAINT)).child(format!("{n} repositor{}", if n == 1 { "y" } else { "ies" })),
                ),
                div()
                    .flex()
                    .flex_none()
                    .gap(px(1.))
                    .child(
                        icon_button(
                            "repos-view",
                            if tree { "icons/list.svg" } else { "icons/list-tree.svg" },
                            if tree { "View as list" } else { "View as tree" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set_tree(!tree, cx))),
                    )
                    .child(
                        icon_button("repos-refresh", "icons/refresh-cw.svg", "Fetch and refresh every repository")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_and_fetch(cx))),
                    ),
            ))
            .child(div().id("repos-list").flex_1().min_h_0().overflow_y_scroll().children(self.panels.iter().map(|(p, _)| p.clone())))
            .into_any_element()
    }
}
