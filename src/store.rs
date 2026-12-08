//! Saved workspaces: a set of terminals and their folders, open files and layout.
//! Same JSON shape as the Electron version, so its workspaces open here unchanged.

use serde::{Deserialize, Serialize};
use serde_json::Value;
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
    #[serde(default)]
    pub collapsed: bool,
    /// Id of the section the group is filed under in the "tabs" layout's project list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// A named heading in the "tabs" layout's project list that holds several projects (groups).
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
}

impl Default for Layout {
    fn default() -> Self {
        Layout { panel: None, panel_width: 280., rail_width: 220., editor_fraction: 0.5, git_tree: false }
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub active_terminal_id: Option<String>,
    #[serde(default)]
    pub open_files: Vec<PathBuf>,
    #[serde(default)]
    pub active_file: Option<PathBuf>,
    #[serde(default)]
    pub layout: Layout,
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
            terminals: vec![t],
            groups: vec![],
            sections: vec![],
            open_files: vec![],
            active_file: None,
            layout: Layout::default(),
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
                collapsed: false,
                section: Some(section.id.clone()),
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

    /// Repair fields so a hand-edited or older file cannot break the app.
    fn normalize(mut self) -> Self {
        if self.folder.as_os_str().is_empty() {
            if let Some(t) = self.terminals.first() {
                self.folder = t.cwd.clone();
            }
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
        // A group with no terminals left is gone, and so is a section with no groups left.
        let used: std::collections::HashSet<String> = self.terminals.iter().filter_map(|t| t.group.clone()).collect();
        self.groups.retain(|g| used.contains(&g.id));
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
        if !self.active_terminal_id.as_ref().is_some_and(|id| self.terminals.iter().any(|t| &t.id == id)) {
            self.active_terminal_id = self.terminals.first().map(|t| t.id.clone());
        }
        self.open_files.retain(|f| f.is_absolute());
        if !self.active_file.as_ref().is_some_and(|f| self.open_files.contains(f)) {
            self.active_file = self.open_files.first().cloned();
        }
        let l = &mut self.layout;
        l.panel_width = l.panel_width.clamp(180., 700.);
        l.rail_width = l.rail_width.clamp(150., 480.);
        l.editor_fraction = l.editor_fraction.clamp(0.15, 0.85);
        self
    }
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
        .map(|arr| arr.iter().filter_map(|w| serde_json::from_value::<Workspace>(w.clone()).ok()).map(Workspace::normalize).collect())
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
        list.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
        list
    }

    pub fn get(&self, id: &str) -> Option<&Workspace> {
        self.state.workspaces.iter().find(|w| w.id == id)
    }

    /// Insert or replace. Returns false when nothing changed.
    pub fn put(&mut self, ws: Workspace) -> bool {
        let ws = ws.normalize();
        match self.state.workspaces.iter_mut().find(|w| w.id == ws.id) {
            Some(existing) if *existing == ws => return false,
            Some(existing) => *existing = ws,
            None => self.state.workspaces.push(ws),
        }
        if self.state.workspaces.len() > MAX_WORKSPACES {
            let keep: Vec<String> = self.recent().into_iter().take(MAX_WORKSPACES).map(|w| w.id).collect();
            self.state.workspaces.retain(|w| keep.contains(&w.id));
        }
        true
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
        assert!(store.put(ws.clone()));
        assert!(!store.put(ws.clone()), "unchanged workspace is not a change");
        store.save().unwrap();
        let again = Store::open(&dir);
        assert_eq!(again.state.workspaces, vec![ws]);
        std::fs::remove_dir_all(dir).ok();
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
