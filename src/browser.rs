//! Opens web links from terminals: in Google Chrome when settings.json says so and it is installed, else in
//! the default browser.

use std::process::{Command, Stdio};

use gpui_kit::*;
use serde_json::{Value, json};

use crate::settings::{LinkBrowser, Settings};
use crate::terminal::links::Url;

pub fn open(url: Url, cx: &mut App) {
    // An address to write to is for the mail app, whatever the browser.
    let chrome = url.is_web() && cx.global::<Settings>().file.open_links_in == LinkBrowser::Chrome;
    if cx.has_global::<Recorded>() {
        let opened = json!({"url": url.as_str(), "browser": if chrome { "chrome" } else { "system" }});
        return cx.global_mut::<Recorded>().0.push(opened);
    }
    if !chrome {
        return cx.open_url(url.as_str());
    }
    let task = cx.background_spawn({
        let url = url.clone();
        async move { in_chrome(&url) }
    });
    cx.spawn(async move |cx| {
        if !task.await {
            cx.update(|cx| cx.open_url(url.as_str()));
        }
    })
    .detach();
}

/// False when Chrome isn't installed. (macOS only, like the program it runs; elsewhere it is false.)
fn in_chrome(url: &Url) -> bool {
    let mut open = Command::new("/usr/bin/open");
    open.args(["-b", "com.google.Chrome", "--", url.as_str()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    open.status().is_ok_and(|s| s.success())
}

// ---------- tests ----------

/// In tests links are noted here, for `state` to show, and none is opened.
#[derive(Default)]
struct Recorded(Vec<Value>);

impl Global for Recorded {}

pub fn record(cx: &mut App) {
    cx.set_global(Recorded::default());
}

pub fn test_state(cx: &App) -> Value {
    cx.try_global::<Recorded>().map_or(Value::Null, |r| Value::Array(r.0.clone()))
}
