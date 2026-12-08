//! Everything Tern can do from a menu or shortcut. Kept apart from the views because the
//! `Action` derive needs the `gpui` crate name unshadowed.

use gpui::{Action, actions};
use serde::Deserialize;

actions!(
    tern,
    [
        NewTerminal,
        NewTerminalInFolder,
        NewProject,
        NewWindow,
        OpenFolder,
        ImportCodeWorkspace,
        SaveFile,
        CloseTab,
        CloseWindow,
        ToggleFiles,
        ToggleGit,
        FocusTerminal,
        ClearTerminal,
        NextTerminal,
        PrevTerminal,
        FontBigger,
        FontSmaller,
        FontReset,
        RenameWorkspace,
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        Minimize,
        Zoom,
        OpenSettings,
        CloseSettings,
        CheckForUpdates,
    ]
);

#[derive(Clone, PartialEq, Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = tern)]
pub struct SelectTerminal {
    pub index: usize,
}

#[derive(Clone, PartialEq, Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = tern)]
pub struct OpenRecent {
    pub id: String,
}

/// Theme from the View menu: "dark", "light" or "system".
#[derive(Clone, PartialEq, Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = tern)]
pub struct SetTheme {
    pub theme: String,
}

/// Show or hide a line in the terminal list: "folder", "branch" or "program".
#[derive(Clone, PartialEq, Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = tern)]
pub struct ToggleListDetail {
    pub detail: String,
}

/// How terminals are shown: "list" (all in the list on the left) or "tabs" (projects on the left,
/// the selected project's terminals as tabs on top).
#[derive(Clone, PartialEq, Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = tern)]
pub struct SetListLayout {
    pub layout: String,
}
