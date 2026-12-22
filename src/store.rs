//! Saved workspaces: a set of terminals and their folders, open files and layout.
//! Same JSON shape as the Electron version, so its workspaces open here unchanged.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Colours a terminal or group can be marked with (see theme::tab_color).
pub const TAB_COLORS: [&str; 9] = ["red", "orange", "yellow", "green", "cyan", "blue", "violet", "pink", "gray"];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalState {
    pub id: String,
    pub cwd: PathBuf,
    /// The folder the terminal was opened in. The file browser and Git panel stay on its project
    /// while the shell moves around with `cd`. Older files have none: it is set to `cwd` on load.
    #[serde(default)]
    pub project: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Id of the group the terminal is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

impl TerminalState {
    pub fn new(cwd: PathBuf) -> Self {
        TerminalState { id: new_id(), project: cwd.clone(), cwd, ..Default::default() }
    }
}

/// A named set of terminals shown together, usually one project's.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Id of the section the group is filed under in the project list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// The project's folder, kept with it so that it stays when its last terminal closes. Older
    /// files have none: it is taken from the group's first terminal on load.
    #[serde(default, skip_serializing_if = "no_path")]
    pub folder: PathBuf,
    /// The repository `folder` is inside, which the project's panels show, noted as its last terminal
    /// closes. None when that is `folder` itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
}

fn no_path(p: &Path) -> bool {
    p.as_os_str().is_empty()
}

/// A named heading in the project list that holds several projects (groups).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
    Files,
    Git,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Layout {
    pub panel: Option<Panel>,
    pub panel_width: f32,
    pub rail_width: f32,
    pub editor_fraction: f32,
    /// The Git panel shows changed files as a folder tree rather than a list.
    pub git_tree: bool,
    /// The project list on the left is collapsed to a strip of squares, one per project, that
    /// still switch between them.
    pub rail_collapsed: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { panel: None, panel_width: 280., rail_width: 220., editor_fraction: 0.5, git_tree: false, rail_collapsed: false }
    }
}

/// What one project has open beside its terminals: its files and which side panel. Each project
/// keeps its own, so switching projects never brings another project's files or panel along.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectView {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open_files: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_file: Option<PathBuf>,
    /// Which of the open files is the preview, the one the next file clicked takes the place of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
}

impl ProjectView {
    pub fn is_empty(&self) -> bool {
        *self == ProjectView::default()
    }
}

/// A project's key in `Workspace::projects`: its group's id, or "" for the terminals in no group.
pub fn project_key(group: &Option<String>) -> String {
    group.clone().unwrap_or_default()
}

/// How a workspace's key in `Workspace::projects` starts: a section open as a workspace keeps its
/// files and panel there too. Group ids are hex digits, so it can't be taken for one.
pub const WORKSPACE_KEY: &str = "section:";

/// A section's key in `Workspace::projects`, for when it is open as a workspace.
pub fn workspace_key(section: &str) -> String {
    format!("{WORKSPACE_KEY}{section}")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folder: PathBuf,
    #[serde(default)]
    pub terminals: Vec<TerminalState>,
    #[serde(default)]
    pub groups: Vec<Group>,
    /// Where the terminals in no group come in the project list: after this many of `groups`.
    #[serde(default)]
    pub loose_at: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub active_terminal_id: Option<String>,
    /// The key in `projects` of the project (or workspace) on screen when no terminal is: one whose
    /// terminals were all closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// The shown project's open files, active file and side panel (`layout.panel`), as older
    /// versions and the Electron version read them. Every project's own are in `projects`.
    #[serde(default)]
    pub open_files: Vec<PathBuf>,
    #[serde(default)]
    pub active_file: Option<PathBuf>,
    #[serde(default)]
    pub layout: Layout,
    /// Each project's open files and side panel, by `project_key`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub projects: BTreeMap<String, ProjectView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_opened_at: u64,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{:x}", now_ms(), (std::process::id() as u64) << 8 | n)
}

impl Workspace {
    pub fn new(folder: &Path) -> Self {
        let t = TerminalState::new(folder.to_path_buf());
        let now = now_ms();
        Workspace {
            id: new_id(),
            name: crate::paths::file_name(folder),
            folder: folder.to_path_buf(),
            active_terminal_id: Some(t.id.clone()),
            shown: None,
            terminals: vec![t],
            groups: vec![],
            loose_at: 0,
            sections: vec![],
            open_files: vec![],
            active_file: None,
            layout: Layout::default(),
            projects: BTreeMap::new(),
            bounds: None,
            created_at: now,
            last_opened_at: now,
        }
    }

    /// A VS Code / Cursor `.code-workspace` file: each folder becomes a project with one terminal,
    /// named as the file names it. Folders that no longer exist are left out.
    pub fn from_code_workspace(file: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(file)?;
        let v: Value = serde_json::from_str(&strip_jsonc(&text)).map_err(|e| anyhow::anyhow!("not a workspace file: {e}"))?;
        let base = file.parent().unwrap_or(Path::new("/"));
        let mut ws = Workspace::new(base);
        ws.terminals.clear();
        ws.name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(ws.name);
        // Its projects stay together under one heading, so several imported workspaces can share a window.
        let section = Section { id: new_id(), name: ws.name.clone(), collapsed: false };
        for f in v.get("folders").and_then(Value::as_array).into_iter().flatten() {
            let Some(p) = f.get("path").and_then(Value::as_str) else { continue };
            let p = p.strip_prefix("~/").map(|rest| crate::paths::home().join(rest)).unwrap_or_else(|| base.join(p));
            let Ok(dir) = p.canonicalize() else { continue };
            if !dir.is_dir() || ws.terminals.iter().any(|t| t.cwd == dir) {
                continue;
            }
            let used: Vec<Option<String>> = ws.groups.iter().map(|g| g.color.clone()).collect();
            let name = f.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).map(String::from);
            let group = Group {
                id: new_id(),
                name: name.unwrap_or_else(|| crate::paths::file_name(&dir)),
                color: Some(crate::theme::next_group_color(&used)),
                section: Some(section.id.clone()),
                folder: dir.clone(),
                root: None,
            };
            let mut t = TerminalState::new(dir);
            t.group = Some(group.id.clone());
            ws.groups.push(group);
            ws.terminals.push(t);
        }
        let Some(first) = ws.terminals.first() else { anyhow::bail!("none of its folders exist on this Mac") };
        ws.folder = first.cwd.clone();
        ws.active_terminal_id = Some(first.id.clone());
        ws.sections.push(section);
        Ok(ws)
    }

    /// The folders of its projects, for the list of recent workspaces: those its terminals were opened
    /// in, then those of projects with no terminal. With no project, the one it was opened with.
    pub fn folders(&self) -> Vec<&Path> {
        let empty = self.groups.iter().filter(|g| !self.terminals.iter().any(|t| t.group.as_ref() == Some(&g.id)));
        let mut folders: Vec<&Path> = vec![];
        for f in self.terminals.iter().map(|t| t.project.as_path()).chain(empty.map(|g| g.folder.as_path())) {
            if !folders.contains(&f) {
                folders.push(f);
            }
        }
        if folders.is_empty() && !self.folder.as_os_str().is_empty() {
            folders.push(&self.folder);
        }
        folders
    }

    /// Repair fields so a hand-edited or older file cannot break the app.
    fn normalize(mut self) -> Self {
        if self.folder.as_os_str().is_empty()
            && let Some(t) = self.terminals.first()
        {
            self.folder = t.cwd.clone();
        }
        if self.name.trim().is_empty() {
            self.name = crate::paths::file_name(&self.folder);
        }
        self.terminals.retain(|t| !t.id.is_empty() && t.cwd.is_absolute());
        let valid_color = |c: &mut Option<String>| {
            if c.as_deref().is_some_and(|c| !TAB_COLORS.contains(&c)) {
                *c = None;
            }
        };
        let mut seen = std::collections::HashSet::new();
        self.groups.retain(|g| !g.id.is_empty() && seen.insert(g.id.clone()));
        for g in &mut self.groups {
            valid_color(&mut g.color);
            if g.name.trim().is_empty() {
                g.name = "Group".into();
            }
        }
        for t in &mut self.terminals {
            if t.title.as_deref().is_some_and(|s| s.trim().is_empty()) {
                t.title = None;
            }
            valid_color(&mut t.color);
            if !t.project.is_absolute() {
                t.project = t.cwd.clone();
            }
            if t.group.as_ref().is_some_and(|g| !self.groups.iter().any(|x| &x.id == g)) {
                t.group = None;
            }
        }
        // A project keeps its folder; an older file's is the folder of its first terminal.
        for g in self.groups.iter_mut().filter(|g| !g.folder.is_absolute()) {
            let first = self.terminals.iter().find(|t| t.group.as_ref() == Some(&g.id));
            g.folder = first.map(|t| t.project.clone()).unwrap_or_default();
        }
        for g in &mut self.groups {
            g.root = g.root.take().filter(|r| r.is_absolute());
        }
        // A group with neither a folder nor a terminal is gone, and so is a section with no groups left.
        self.groups.retain(|g| g.folder.is_absolute());
        let mut seen = std::collections::HashSet::new();
        self.sections.retain(|s| !s.id.is_empty() && seen.insert(s.id.clone()));
        for g in &mut self.groups {
            if g.section.as_ref().is_some_and(|s| !self.sections.iter().any(|x| &x.id == s)) {
                g.section = None;
            }
        }
        let filed: std::collections::HashSet<String> = self.groups.iter().filter_map(|g| g.section.clone()).collect();
        self.sections.retain(|s| filed.contains(&s.id));
        for s in &mut self.sections {
            if s.name.trim().is_empty() {
                s.name = "Section".into();
            }
        }
        let mut live: std::collections::HashSet<String> = self.terminals.iter().map(|t| project_key(&t.group)).collect();
        live.extend(self.groups.iter().map(|g| g.id.clone()));
        live.extend(self.sections.iter().map(|s| workspace_key(&s.id)));
        self.shown = self.shown.take().filter(|k| !k.is_empty() && live.contains(k));
        if self.shown.is_some() {
            self.active_terminal_id = None;
        } else if !self.active_terminal_id.as_ref().is_some_and(|id| self.terminals.iter().any(|t| &t.id == id)) {
            self.active_terminal_id = self.terminals.first().map(|t| t.id.clone());
        }
        self.open_files.retain(|f| f.is_absolute());
        if !self.active_file.as_ref().is_some_and(|f| self.open_files.contains(f)) {
            self.active_file = self.open_files.first().cloned();
        }
        // Each project's, and each section's (its files and panel as a workspace).
        self.projects.retain(|k, _| live.contains(k));
        for v in self.projects.values_mut() {
            v.open_files.retain(|f| f.is_absolute());
            if !v.active_file.as_ref().is_some_and(|f| v.open_files.contains(f)) {
                v.active_file = v.open_files.first().cloned();
            }
            v.preview = v.preview.take().filter(|f| v.open_files.contains(f));
        }
        self.projects.retain(|_, v| !v.is_empty());
        let l = &mut self.layout;
        l.panel_width = l.panel_width.clamp(180., 700.);
        l.rail_width = l.rail_width.clamp(150., 480.);
        l.editor_fraction = l.editor_fraction.clamp(0.15, 0.85);
        self
    }

    /// A file from before each project kept its own files has only what was on screen
    /// (`open_files`, `active_file`, `layout.panel`): that belongs to the project shown then, the
    /// active terminal's. So does what a window showed that had no terminal left. For workspaces
    /// read from disk, after `normalize`; a workspace saved since has `projects` whenever it has
    /// anything open.
    fn adopt_legacy_view(mut self) -> Self {
        if self.projects.is_empty() && (!self.open_files.is_empty() || self.layout.panel.is_some()) {
            let shown = self.terminals.iter().find(|t| self.active_terminal_id.as_ref() == Some(&t.id)).map(|t| project_key(&t.group)).unwrap_or_default();
            let view = ProjectView { open_files: self.open_files.clone(), active_file: self.active_file.clone(), preview: None, panel: self.layout.panel };
            self.projects.insert(shown, view);
        }
        self
    }
}

/// What `Store::put` changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    /// The workspace was already stored just so.
    Unchanged,
    /// The workspace changed, in nothing the list of recent workspaces shows.
    Changed,
    /// A workspace was added, renamed or opened: the list of recent workspaces changed with it.
    Relisted,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub open_windows: Vec<String>,
}

fn one() -> u32 {
    1
}

/// Parse saved state, keeping every valid workspace even when others are malformed.
pub fn parse_state(text: &str) -> State {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return State { version: 1, ..Default::default() } };
    let workspaces: Vec<Workspace> = v
        .get("workspaces")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|w| serde_json::from_value::<Workspace>(w.clone()).ok()).map(|w| w.normalize().adopt_legacy_view()).collect())
        .unwrap_or_default();
    let open_windows = v
        .get("openWindows")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).filter(|id| workspaces.iter().any(|w| w.id == *id)).map(String::from).collect())
        .unwrap_or_default();
    State { version: 1, workspaces, open_windows }
}

/// VS Code's JSON with comments and trailing commas, as plain JSON.
fn strip_jsonc(text: &str) -> String {
    let b = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let (mut i, mut in_str) = (0, false);
    while i < b.len() {
        let ch = b[i];
        if in_str {
            out.push(ch);
            if ch == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 1;
            } else if ch == b'"' {
                in_str = false;
            }
            i += 1;
        } else if ch == b'"' {
            in_str = true;
            out.push(ch);
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i = text[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
        } else if ch == b'}' || ch == b']' {
            // Drop a comma left before the closing bracket.
            let end = out.iter().rposition(|c| !c.is_ascii_whitespace());
            if let Some(e) = end.filter(|&e| out[e] == b',') {
                out.remove(e);
            }
            out.push(ch);
            i += 1;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

const MAX_WORKSPACES: usize = 50;

/// `~/Library/Application Support/Tern`, or TERN_USER_DATA (tests use a throwaway folder).
pub fn data_dir() -> PathBuf {
    std::env::var_os("TERN_USER_DATA").map(PathBuf::from).unwrap_or_else(|| dirs::data_dir().unwrap_or_else(crate::paths::home).join("Tern"))
}

/// Workspaces on disk. Writes go to a temporary file first, then replace the real one.
pub struct Store {
    file: PathBuf,
    pub state: State,
}

impl Store {
    /// `~/Library/Application Support/Tern/state.json`. On first run, workspaces are imported
    /// from the Electron version's `workspaces.json` in the same folder.
    pub fn open_default() -> Self {
        Self::open(&data_dir())
    }

    pub fn open(dir: &Path) -> Self {
        let file = dir.join("state.json");
        let state = std::fs::read_to_string(&file)
            .or_else(|_| std::fs::read_to_string(dir.join("workspaces.json")))
            .map(|t| parse_state(&t))
            .unwrap_or_else(|_| State { version: 1, ..Default::default() });
        Store { file, state }
    }

    /// Most recently opened first.
    pub fn recent(&self) -> Vec<Workspace> {
        let mut list = self.state.workspaces.clone();
        list.sort_by_key(|w| std::cmp::Reverse(w.last_opened_at));
        list
    }

    /// The ids and names of the `n` workspaces opened last, in the order of `recent`, without
    /// copying the workspaces.
    pub fn recent_names(&self, n: usize) -> Vec<(String, String)> {
        let mut list: Vec<&Workspace> = self.state.workspaces.iter().collect();
        list.sort_by_key(|w| std::cmp::Reverse(w.last_opened_at));
        list.into_iter().take(n).map(|w| (w.id.clone(), w.name.clone())).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Workspace> {
        self.state.workspaces.iter().find(|w| w.id == id)
    }

    /// The workspace saved for `folder`, the one opened last if there are several.
    pub fn with_folder(&self, folder: &Path) -> Option<&Workspace> {
        self.state.workspaces.iter().filter(|w| w.folder == folder).max_by_key(|w| w.last_opened_at)
    }

    /// Insert or replace, and say what that changed.
    pub fn put(&mut self, ws: Workspace) -> Put {
        let ws = ws.normalize();
        let relisted = match self.state.workspaces.iter_mut().find(|w| w.id == ws.id) {
            Some(existing) if *existing == ws => return Put::Unchanged,
            Some(existing) => {
                // The list of recent workspaces shows their names, in the order they were opened.
                let relisted = existing.name != ws.name || existing.last_opened_at != ws.last_opened_at;
                *existing = ws;
                relisted
            }
            None => {
                self.state.workspaces.push(ws);
                true
            }
        };
        if self.state.workspaces.len() > MAX_WORKSPACES {
            let keep: Vec<String> = self.recent().into_iter().take(MAX_WORKSPACES).map(|w| w.id).collect();
            self.state.workspaces.retain(|w| keep.contains(&w.id));
        }
        if relisted { Put::Relisted } else { Put::Changed }
    }

    pub fn remove(&mut self, id: &str) {
        self.state.workspaces.retain(|w| w.id != id);
        self.state.open_windows.retain(|w| w != id);
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.state)?)?;
        std::fs::rename(&tmp, &self.file)
    }
}

/// "just now", "5 minutes ago", "yesterday", "3 days ago".
pub fn time_ago(then_ms: u64, now: u64) -> String {
    let s = now.saturating_sub(then_ms) / 1000;
    let m = (s + 30) / 60;
    let h = (m + 30) / 60;
    let d = (h + 12) / 24;
    match () {
        _ if s < 60 => "just now".into(),
        _ if m < 60 => {
            if m == 1 {
                "1 minute ago".into()
            } else {
                format!("{m} minutes ago")
            }
        }
        _ if h < 24 => {
            if h == 1 {
                "1 hour ago".into()
            } else {
                format!("{h} hours ago")
            }
        }
        _ if d == 1 => "yesterday".into(),
        _ => format!("{d} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_electron_format_and_repairs_fields() {
        let s = parse_state(
            r#"{"version":1,"openWindows":["w1","gone"],"workspaces":[
              {"id":"w1","name":"  ","terminals":[{"id":"t1","cwd":"/x/proj"},{"id":"t2","cwd":"rel"},{"id":"t3","cwd":"/y","title":""}],
               "activeTerminalId":"nope","openFiles":["/x/proj/a.ts"],"activeFile":"/other",
               "layout":{"panel":"git","panelWidth":99999,"railWidth":220,"editorFraction":0.5}},
              {"name":"no id"}]}"#,
        );
        assert_eq!(s.workspaces.len(), 1);
        let w = &s.workspaces[0];
        assert_eq!(w.name, "proj");
        assert_eq!(w.folder, PathBuf::from("/x/proj"));
        assert_eq!(w.terminals.len(), 2);
        assert_eq!(w.terminals[1].title, None);
        assert_eq!(w.terminals[0].project, PathBuf::from("/x/proj"), "an older file's terminal keeps its folder as its project");
        assert_eq!(w.active_terminal_id.as_deref(), Some("t1"));
        assert_eq!(w.active_file, Some(PathBuf::from("/x/proj/a.ts")));
        assert_eq!(w.layout.panel, Some(Panel::Git));
        assert_eq!(w.layout.panel_width, 700.);
        assert_eq!(s.open_windows, vec!["w1".to_string()]);
    }

    #[test]
    fn put_reports_changes_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("tern-store-{}", new_id()));
        let mut store = Store::open(&dir);
        let ws = Workspace::new(Path::new("/code/api"));
        assert_eq!(store.put(ws.clone()), Put::Relisted, "a new workspace is one more in the list of recent ones");
        assert_eq!(store.put(ws.clone()), Put::Unchanged, "unchanged workspace is not a change");
        // What the list of recent workspaces shows changes only with a name or the time one was opened.
        let mut ws = ws;
        ws.layout.rail_width = 300.;
        assert_eq!(store.put(ws.clone()), Put::Changed, "a wider list of terminals does not change that list");
        ws.name = "api server".into();
        assert_eq!(store.put(ws.clone()), Put::Relisted, "a new name does");
        ws.last_opened_at += 1;
        assert_eq!(store.put(ws.clone()), Put::Relisted, "and so does opening it");
        ws.name = "api".into();
        store.put(ws.clone());
        let ws = store.get(&ws.id).cloned().unwrap();
        let older = Workspace { last_opened_at: ws.last_opened_at - 1, ..Workspace::new(Path::new("/code/web")) };
        assert_eq!(store.put(older.clone()), Put::Relisted);
        let names = |s: &Store, n| s.recent_names(n).into_iter().map(|(_, name)| name).collect::<Vec<_>>();
        assert_eq!(names(&store, 12), ["api", "web"], "the one opened last first");
        assert_eq!(names(&store, 1), ["api"]);
        let order: Vec<String> = store.recent().into_iter().map(|w| w.id).collect();
        assert_eq!(store.recent_names(12).into_iter().map(|(id, _)| id).collect::<Vec<_>>(), order, "as recent() orders them");
        store.remove(&older.id);
        store.save().unwrap();
        let again = Store::open(&dir);
        assert_eq!(again.state.workspaces, vec![ws]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn finds_the_workspace_of_a_folder_opened_last() {
        let mut store = Store { file: PathBuf::new(), state: State::default() };
        let opened = |folder: &str, at| Workspace { last_opened_at: at, ..Workspace::new(Path::new(folder)) };
        let (older, newer) = (opened("/code/api", 1), opened("/code/api", 3));
        for ws in [&older, &newer, &opened("/code/web", 5)] {
            store.put(ws.clone());
        }
        assert_eq!(store.with_folder(Path::new("/code/api")).map(|w| &w.id), Some(&newer.id));
        assert!(store.with_folder(Path::new("/code")).is_none());
    }

    #[test]
    fn keeps_groups_and_colours_and_drops_broken_ones() {
        let s = parse_state(
            r#"{"workspaces":[{"id":"w","name":"x","terminals":[
                {"id":"a","cwd":"/p","color":"blue","group":"g1"},
                {"id":"b","cwd":"/p","color":"plaid","group":"missing"},
                {"id":"c","cwd":"/q/sub","project":"/q"}],
              "groups":[{"id":"g1","name":"proj","color":"green"},{"id":"g2","name":"empty"},{"id":"g1","name":"dup"}]}]}"#,
        );
        let w = &s.workspaces[0];
        assert_eq!(w.terminals[0].color.as_deref(), Some("blue"));
        assert_eq!(w.terminals[0].group.as_deref(), Some("g1"));
        assert_eq!(w.terminals[1].color, None, "unknown colour dropped");
        assert_eq!(w.terminals[1].group, None, "unknown group dropped");
        assert_eq!(w.groups.len(), 1, "empty and duplicate groups dropped");
        assert_eq!(w.groups[0].color.as_deref(), Some("green"));
        assert_eq!(w.terminals[2].project, PathBuf::from("/q"), "the project stays where the terminal was opened");
    }

    #[test]
    fn keeps_sections_and_drops_broken_ones() {
        let s = parse_state(
            r#"{"workspaces":[{"id":"w","name":"x","terminals":[
                {"id":"a","cwd":"/p","group":"g1"},{"id":"b","cwd":"/q","group":"g2"},{"id":"c","cwd":"/r","group":"g3"}],
              "groups":[{"id":"g1","name":"api","section":"s1"},{"id":"g2","name":"web","section":"gone"},{"id":"g3","name":"blog"}],
              "sections":[{"id":"s1","name":"Client work","collapsed":true},{"id":"s2","name":"empty"},{"id":"s1","name":"dup"},{"id":"s3","name":" "}]}]}"#,
        );
        let w = &s.workspaces[0];
        assert_eq!(w.groups[0].section.as_deref(), Some("s1"));
        assert_eq!(w.groups[1].section, None, "unknown section dropped");
        assert_eq!(w.sections.len(), 1, "empty and duplicate sections dropped");
        assert_eq!((w.sections[0].name.as_str(), w.sections[0].collapsed), ("Client work", true));
        let old = parse_state(r#"{"workspaces":[{"id":"w","name":"x","terminals":[{"id":"a","cwd":"/p"}]}]}"#);
        assert!(old.workspaces[0].sections.is_empty(), "an older file has no sections");
    }

    #[test]
    fn a_section_keeps_its_files_and_panel_as_a_workspace() {
        let s = parse_state(
            r#"{"workspaces":[{"id":"w","name":"x","terminals":[{"id":"a","cwd":"/p","group":"g1"}],
              "groups":[{"id":"g1","name":"api","section":"s1"}],"sections":[{"id":"s1","name":"Client work"}],
              "projects":{"section:s1":{"openFiles":["/p/a.rs"],"panel":"git"},"section:gone":{"panel":"files"}}}]}"#,
        );
        let w = &s.workspaces[0];
        assert_eq!(w.projects[&workspace_key("s1")].panel, Some(Panel::Git));
        assert!(!w.projects.contains_key("section:gone"), "a section that is gone is dropped");
    }

    #[test]
    fn each_project_keeps_its_own_files_and_panel() {
        let s = parse_state(
            r#"{"workspaces":[{"id":"w","name":"x","activeTerminalId":"b","terminals":[
                {"id":"a","cwd":"/p","group":"g1"},{"id":"b","cwd":"/q","group":"g2"},{"id":"c","cwd":"/r"}],
              "groups":[{"id":"g1","name":"api"},{"id":"g2","name":"web"}],
              "openFiles":["/q/b.ts"],"activeFile":"/q/b.ts","layout":{"panel":"files"},
              "projects":{"g1":{"openFiles":["/p/a.rs","rel.rs"],"activeFile":"/elsewhere","panel":"git"},
                          "g2":{"openFiles":["/q/b.ts"],"activeFile":"/q/b.ts","panel":"files"},
                          "":{"panel":"files"},"gone":{"openFiles":["/z/z.rs"]}}}]}"#,
        );
        let w = &s.workspaces[0];
        let g1 = &w.projects["g1"];
        assert_eq!(g1.open_files, vec![PathBuf::from("/p/a.rs")], "a relative path is dropped");
        assert_eq!(g1.active_file, Some(PathBuf::from("/p/a.rs")), "the active file is one of the open ones");
        assert_eq!(g1.panel, Some(Panel::Git));
        assert_eq!(w.projects[""].panel, Some(Panel::Files), "the terminals in no group are a project too");
        assert!(!w.projects.contains_key("gone"), "a project with no terminals left is dropped");

        // Which file is the preview: one of the open ones, saved only when there is one.
        let preview = |files: &str| {
            let json = format!(r#"{{"workspaces":[{{"id":"w","name":"x","terminals":[{{"id":"a","cwd":"/p"}}],"projects":{{"":{files}}}}}]}}"#);
            parse_state(&json).workspaces[0].projects[""].clone()
        };
        let with = preview(r#"{"openFiles":["/p/a.rs","/p/b.rs"],"preview":"/p/b.rs"}"#);
        assert_eq!(with.preview, Some(PathBuf::from("/p/b.rs")));
        assert_eq!(serde_json::from_value::<ProjectView>(serde_json::to_value(&with).unwrap()).unwrap(), with);
        assert_eq!(preview(r#"{"openFiles":["/p/a.rs"],"preview":"/p/gone.rs"}"#).preview, None, "a preview that is not open is dropped");
        let without = preview(r#"{"openFiles":["/p/a.rs"]}"#);
        assert_eq!(without.preview, None, "an older file has none");
        assert!(!serde_json::to_string(&without).unwrap().contains("preview"));

        // An older file has only the shown project's: they go to that project, and the others start empty.
        let old = parse_state(
            r#"{"workspaces":[{"id":"w","name":"x","activeTerminalId":"b","terminals":[
                {"id":"a","cwd":"/p","group":"g1"},{"id":"b","cwd":"/q","group":"g2"}],
              "groups":[{"id":"g1","name":"api"},{"id":"g2","name":"web"}],
              "openFiles":["/q/b.ts"],"layout":{"panel":"git"}}]}"#,
        );
        // So does what a window showed that had no terminal left: its files open with the terminal it starts with.
        let bare = parse_state(r#"{"workspaces":[{"id":"w","name":"x","folder":"/q","terminals":[],"openFiles":["/q/b.ts"]}]}"#);
        assert_eq!(bare.workspaces[0].projects[""].open_files, vec![PathBuf::from("/q/b.ts")]);
        let w = &old.workspaces[0];
        assert_eq!(w.projects.len(), 1);
        assert_eq!(
            w.projects["g2"],
            ProjectView { open_files: vec![PathBuf::from("/q/b.ts")], active_file: Some(PathBuf::from("/q/b.ts")), preview: None, panel: Some(Panel::Git) }
        );
    }

    #[test]
    fn a_project_with_a_folder_outlives_its_terminals() {
        let text = r#"{"workspaces":[{"id":"w","name":"w","folder":"/p/a",
            "terminals":[{"id":"t","cwd":"/p/a/src","project":"/p/a","group":"ga"}],
            "groups":[{"id":"ga","name":"a"},{"id":"gb","name":"b","folder":"/p/b","section":"s"},{"id":"gc","name":"c"}],
            "sections":[{"id":"s","name":"S"}],
            "projects":{"gb":{"panel":"files"},"gc":{"panel":"git"}},"shown":"gb"}]}"#;
        let ws = &parse_state(text).workspaces[0];
        let ids: Vec<&str> = ws.groups.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["ga", "gb"], "gc has neither a terminal nor a folder");
        assert_eq!(ws.groups[0].folder, PathBuf::from("/p/a"), "filled from its first terminal's project");
        assert_eq!(ws.sections.len(), 1, "a section holding only an empty project stays");
        assert!(ws.projects.contains_key("gb") && !ws.projects.contains_key("gc"));
        assert_eq!(ws.shown.as_deref(), Some("gb"));
        assert_eq!(ws.active_terminal_id, None, "the window opens on the empty project, not on a terminal");
    }

    #[test]
    fn the_folders_of_a_workspace_include_those_of_projects_with_no_terminal() {
        let text = r#"{"workspaces":[{"id":"w","name":"w","folder":"/p/a",
            "terminals":[{"id":"t","cwd":"/p/a/src","project":"/p/a/src","group":"ga"},{"id":"u","cwd":"/p/a/src","group":"ga"},{"id":"v","cwd":"/p/c"}],
            "groups":[{"id":"ga","name":"a","folder":"/p/a"},{"id":"gb","name":"b","folder":"/p/b"}]}]}"#;
        assert_eq!(parse_state(text).workspaces[0].folders(), [Path::new("/p/a/src"), Path::new("/p/c"), Path::new("/p/b")]);
        let bare = r#"{"workspaces":[{"id":"w","name":"w","folder":"/p/a","terminals":[]}]}"#;
        assert_eq!(parse_state(bare).workspaces[0].folders(), [Path::new("/p/a")], "with no project, the folder it was opened with");
    }

    #[test]
    fn shown_is_dropped_when_it_names_nothing() {
        let text = r#"{"workspaces":[{"id":"w","name":"w","folder":"/p/a",
            "terminals":[{"id":"t","cwd":"/p/a","group":"ga"}],"groups":[{"id":"ga","name":"a"}],"shown":"gone"}]}"#;
        let ws = &parse_state(text).workspaces[0];
        assert_eq!(ws.shown, None);
        assert_eq!(ws.active_terminal_id.as_deref(), Some("t"));
    }

    #[test]
    fn an_older_file_keeps_every_group_where_it_was() {
        let text = r#"{"workspaces":[{"id":"w","name":"w","folder":"/p/a",
            "terminals":[{"id":"t","cwd":"/p/a","group":"ga"},{"id":"u","cwd":"/p/b","group":"gb"}],
            "groups":[{"id":"gb","name":"b"},{"id":"ga","name":"a"}]}]}"#;
        let ws = &parse_state(text).workspaces[0];
        let got: Vec<(&str, &Path)> = ws.groups.iter().map(|g| (g.id.as_str(), g.folder.as_path())).collect();
        assert_eq!(got, [("gb", Path::new("/p/b")), ("ga", Path::new("/p/a"))]);
        assert!(!serde_json::to_string(ws).unwrap().contains("shown"), "saved only when no terminal is on screen");
    }

    #[test]
    fn time_ago_words() {
        let now = 1_000_000_000_000;
        assert_eq!(time_ago(now - 10_000, now), "just now");
        assert_eq!(time_ago(now - 60_000, now), "1 minute ago");
        assert_eq!(time_ago(now - 5 * 60_000, now), "5 minutes ago");
        assert_eq!(time_ago(now - 3 * 3_600_000, now), "3 hours ago");
        assert_eq!(time_ago(now - 26 * 3_600_000, now), "yesterday");
        assert_eq!(time_ago(now - 5 * 86_400_000, now), "5 days ago");
    }

    #[test]
    fn imports_code_workspace_with_comments() {
        let dir = std::env::temp_dir().join(format!("tern-cws-{}", new_id()));
        std::fs::create_dir_all(dir.join("api")).unwrap();
        // macOS temp dirs sit behind the /var -> /private/var symlink; imports store real paths.
        let dir = dir.canonicalize().unwrap();
        std::fs::create_dir_all(dir.join("web")).unwrap();
        let file = dir.join("My App.code-workspace");
        std::fs::write(
            &file,
            r#"{
              // Cursor writes comments and trailing commas
              "folders": [
                { "name": "Backend (django)", "path": "api" }, /* relative */
                { "path": "./web", },
                { "path": "missing" },
                { "path": "api" },
              ],
              "settings": { "url": "http://x//y" },
            }"#,
        )
        .unwrap();
        let w = Workspace::from_code_workspace(&file).unwrap();
        assert_eq!(w.name, "My App");
        let names: Vec<_> = w.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Backend (django)", "web"], "missing and repeated folders are left out");
        assert_eq!(w.terminals[1].cwd, dir.join("web"));
        assert_eq!(w.terminals[1].group.as_ref(), Some(&w.groups[1].id));
        assert_eq!(w.active_terminal_id.as_ref(), Some(&w.terminals[0].id));
        assert_eq!(w.sections.len(), 1);
        assert_eq!(w.sections[0].name, "My App");
        assert!(w.groups.iter().all(|g| g.section.as_ref() == Some(&w.sections[0].id)), "every project is in the workspace's section");
        assert_eq!(w.clone().normalize(), w, "already valid as saved state");
        std::fs::write(&file, r#"{"folders":[{"path":"nope"}]}"#).unwrap();
        assert!(Workspace::from_code_workspace(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
