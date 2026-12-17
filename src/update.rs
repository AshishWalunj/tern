//! Updates from the project's GitHub releases. Tern asks GitHub for the latest release a few
//! seconds after it starts and then every hour, sleep included; when that release is newer than
//! this build, a card offers it: next to the settings button in the list on the left, or at the
//! bottom right when that list isn't shown in full. Updating downloads the release's zip, checks
//! it against the release's SHA-256 file and puts the new app in place of this one; a restart then
//! runs it.
//!
//! macOS only: it uses curl, ditto, shasum, plutil and codesign, which every Mac has, so Tern
//! needs no HTTP library. Only a build running from Tern.app checks; development builds don't.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::Value;

use crate::theme::{self, c};
use crate::ui;

/// The latest release, from GitHub's API. TERN_UPDATE_URL replaces it (tests, or a mirror).
const LATEST: &str = "https://api.github.com/repos/Nirmitee-tech/tern/releases/latest";
/// The release file that holds the app; its checksum is this name plus ".sha256".
pub const ASSET: &str = "Tern-macos.zip";
/// After Tern starts or the Mac wakes: the network may still be coming up.
const SETTLE: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

/// This build's version.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Download addresses of the app's zip and its checksum file.
    pub zip: String,
    pub sha256: Option<String>,
    /// The release's page, with its notes.
    pub page: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    /// A check you asked for (an automatic one shows nothing unless it finds a new version).
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    /// Installed in place of this app; it runs from the next start.
    Ready(Release),
    Failed {
        release: Option<Release>,
        error: String,
    },
}

pub struct Updates {
    pub status: Status,
    /// The installed app this build runs from, which an update replaces.
    pub app: Option<PathBuf>,
    /// A version you said "Later" to: not offered again by an automatic check.
    later: Option<String>,
    checking: bool,
    /// How the last check went; None before the first one.
    pub checked: Option<Result<(), String>>,
    /// When the next automatic check is due, by the clock, and the timer that waits for it.
    due: SystemTime,
    timer: Option<Task<()>>,
}

impl Global for Updates {}

/// The app bundle this build runs from (TERN_UPDATE_APP for tests), or None for a development build.
fn installed_app() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TERN_UPDATE_APP") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    // Tern.app/Contents/MacOS/Tern
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension().is_some_and(|e| e == "app") && app.is_dir()).then(|| app.to_path_buf())
}

fn latest_url() -> String {
    std::env::var("TERN_UPDATE_URL").unwrap_or_else(|_| LATEST.into())
}

fn enabled(cx: &App) -> bool {
    cx.global::<crate::settings::Settings>().file.check_for_updates
}

fn settle() -> Duration {
    if std::env::var_os("TERN_UPDATE_URL").is_some() { Duration::ZERO } else { SETTLE }
}

/// The time between checks (TERN_UPDATE_EVERY, in seconds, for tests).
fn check_every() -> Duration {
    std::env::var("TERN_UPDATE_EVERY").ok().and_then(|s| s.parse().ok()).map_or(CHECK_EVERY, Duration::from_secs)
}

/// Start checking: soon after launch, then every hour.
pub fn init(cx: &mut App) {
    let app = installed_app();
    let active = app.is_some();
    cx.set_global(Updates { status: Status::Idle, app, later: None, checking: false, checked: None, due: SystemTime::now(), timer: None });
    if !active {
        return;
    }
    schedule(settle(), cx);
    cx.on_system_wake(woke).detach();
}

/// Make the next automatic check `wait` from now, in place of the one that was coming.
fn schedule(wait: Duration, cx: &mut App) {
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| {
            // First, so there is a next one even when this check doesn't run (one is running, or they are off).
            schedule(check_every(), cx);
            check(false, cx);
        });
    });
    let u = cx.global_mut::<Updates>();
    u.due = SystemTime::now() + wait;
    u.timer = Some(timer);
}

/// The Mac woke up. Timers stand still while it sleeps, so wait only for what the clock says is left.
fn woke(cx: &mut App) {
    let wait = until_due(cx.global::<Updates>().due, SystemTime::now(), check_every());
    schedule(wait.max(settle()), cx);
}

/// How long until `due`: nothing once it has passed, and never more than `every`, however far the clock was set back.
fn until_due(due: SystemTime, now: SystemTime, every: Duration) -> Duration {
    due.duration_since(now).unwrap_or_default().min(every)
}

/// For tests: wake up as if the Mac had slept for `asleep`.
pub fn test_woke(asleep: Duration, cx: &mut App) {
    let u = cx.global_mut::<Updates>();
    u.due = u.due.checked_sub(asleep).unwrap_or(SystemTime::UNIX_EPOCH);
    woke(cx);
}

fn set_status(status: Status, cx: &mut App) {
    cx.global_mut::<Updates>().status = status;
    cx.refresh_windows();
}

/// Ask GitHub for the latest release. `manual`: you asked, so "up to date" and errors are shown
/// too; an automatic check stays quiet unless it finds a new version.
pub fn check(manual: bool, cx: &mut App) {
    let u = cx.global::<Updates>();
    if u.checking || u.app.is_none() || matches!(u.status, Status::Downloading(_) | Status::Ready(_)) || (!manual && !enabled(cx)) {
        return;
    }
    cx.global_mut::<Updates>().checking = true;
    if manual {
        cx.global_mut::<Updates>().later = None;
        set_status(Status::Checking, cx);
    }
    let url = latest_url();
    let task = cx.background_spawn(async move { fetch(&url).and_then(|text| parse_release(&text)) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            if result.is_err() {
                // Offline or GitHub busy: try again well before the next check would be.
                schedule(check_every() / 6, cx);
            }
            let u = cx.global_mut::<Updates>();
            u.checking = false;
            u.checked = Some(result.as_ref().map(|_| ()).map_err(String::clone));
            if matches!(u.status, Status::Downloading(_) | Status::Ready(_)) {
                // You clicked Update while this check ran: what that shows stays.
                return;
            }
            let status = match result {
                Ok(Some(r)) if is_newer(&r.version, current()) => {
                    if !manual && u.later.as_deref() == Some(r.version.as_str()) {
                        u.status.clone()
                    } else {
                        Status::Available(r)
                    }
                }
                Ok(_) if manual => Status::UpToDate,
                Ok(_) => Status::Idle,
                Err(error) if manual => Status::Failed { release: None, error },
                Err(_) => u.status.clone(),
            };
            let up_to_date = status == Status::UpToDate;
            set_status(status, cx);
            if up_to_date {
                // "Up to date" is shown for a few seconds, then goes away.
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    cx.update(|cx| {
                        if cx.global::<Updates>().status == Status::UpToDate {
                            set_status(Status::Idle, cx);
                        }
                    });
                })
                .detach();
            }
        });
    })
    .detach();
}

/// Hide the offer until a newer version comes (or you check again), or clear a failure.
pub fn later(cx: &mut App) {
    let version = match &cx.global::<Updates>().status {
        Status::Available(r) => Some(r.version.clone()),
        Status::Failed { release, .. } => release.as_ref().map(|r| r.version.clone()),
        _ => None,
    };
    cx.global_mut::<Updates>().later = version;
    set_status(Status::Idle, cx);
}

/// Download the offered release and put it in place of the installed app.
pub fn install(cx: &mut App) {
    let u = cx.global::<Updates>();
    let release = match &u.status {
        Status::Available(r) | Status::Failed { release: Some(r), .. } => r.clone(),
        _ => return,
    };
    let Some(app) = u.app.clone() else { return };
    set_status(Status::Downloading(release.clone()), cx);
    let task = cx.background_spawn({
        let release = release.clone();
        async move { download_and_replace(&release, &app) }
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(()) => set_status(Status::Ready(release), cx),
            Err(error) => set_status(Status::Failed { release: Some(release), error }, cx),
        });
    })
    .detach();
}

/// Quit and open the updated app, after asking when programs are running in terminals.
pub fn restart(cx: &mut App) {
    let Some(app) = cx.global::<Updates>().app.clone() else { return };
    let views = cx.global::<crate::app::AppState>().views.clone();
    let running: Vec<String> = views.iter().filter_map(|(_, v)| v.upgrade()).flat_map(|v| v.read(cx).running_programs(cx)).collect();
    if running.is_empty() {
        crate::app::quit_then_open(Some(app), cx);
        return;
    }
    let Some(handle) = cx.active_window().or_else(|| views.first().map(|(h, _)| *h)) else { return };
    let detail = format!(
        "{} {} running in your terminals and will be stopped. Your terminals reopen in their folders.",
        running.join(", "),
        if running.len() == 1 { "is" } else { "are" }
    );
    // Deferred: a click on Restart runs inside its window's update, and that window cannot be
    // updated again until the click is handled, so the question would never show.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            let answer = window.prompt(PromptLevel::Warning, "Restart Tern to finish updating?", Some(&detail), &["Restart", "Later"], cx);
            cx.spawn(async move |cx| {
                if answer.await == Ok(0) {
                    cx.update(|cx| crate::app::quit_then_open(Some(app), cx));
                }
            })
            .detach();
        });
    });
}

/// After this process exits, open `app` (the updated Tern).
pub fn open_after_exit(app: &Path) {
    use std::os::unix::process::CommandExt;
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$0\"", std::process::id());
    let spawned =
        Command::new("/bin/sh").arg("-c").arg(script).arg(app).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn();
    if let Err(e) = spawned {
        eprintln!("tern: could not reopen after the update: {e}");
    }
}

// ---------- the work, on a background thread ----------

/// Run a program; its output on success, else its error message.
fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("{program} failed ({})", out.status) } else { err })
    }
}

fn user_agent() -> String {
    format!("Tern/{}", current())
}

fn fetch(url: &str) -> Result<String, String> {
    let ua = user_agent();
    run("/usr/bin/curl", &["-fsSL", "--max-time", "20", "-A", &ua, "-H", "Accept: application/vnd.github+json", url])
        .map_err(|e| format!("Couldn't reach the release server ({e})."))
}

fn plist_value(app: &Path, key: &str) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    run("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", &plist.to_string_lossy()]).ok().map(|s| s.trim().to_string())
}

/// Download `release`, check it, and swap it in for `app`. The new app is unpacked next to the
/// old one (so the swap is two renames on one disk), and the old app is deleted afterwards.
fn download_and_replace(release: &Release, app: &Path) -> Result<(), String> {
    let parent = app.parent().ok_or("The app has no folder.")?;
    let stage = parent.join(format!(".tern-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| format!("Can't write to {}: {e}", parent.display()))?;
    let result = (|| {
        let ua = user_agent();
        let zip = stage.join(ASSET);
        let zip_s = zip.to_string_lossy().into_owned();
        run("/usr/bin/curl", &["-fsSL", "--max-time", "900", "-A", &ua, "-o", &zip_s, &release.zip]).map_err(|e| format!("Download failed ({e})."))?;
        let sha_url = release.sha256.as_deref().ok_or("The release has no checksum file, so it can't be checked.")?;
        let expected = parse_checksum(&run("/usr/bin/curl", &["-fsSL", "--max-time", "60", "-A", &ua, sha_url])?)
            .ok_or("The release's checksum file is not a SHA-256 checksum.")?;
        let actual = parse_checksum(&run("/usr/bin/shasum", &["-a", "256", &zip_s])?).ok_or("Couldn't checksum the download.")?;
        if actual != expected {
            return Err("The download doesn't match the release's checksum.".into());
        }
        let unpacked = stage.join("unpacked");
        run("/usr/bin/ditto", &["-x", "-k", &zip_s, &unpacked.to_string_lossy()])?;
        let new_app = std::fs::read_dir(&unpacked)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .ok_or("The download has no app in it.")?;
        // The same app, at the version the release says.
        if plist_value(&new_app, "CFBundleIdentifier") != plist_value(app, "CFBundleIdentifier") {
            return Err("The download is not Tern.".into());
        }
        let version = plist_value(&new_app, "CFBundleShortVersionString").unwrap_or_default();
        if version != release.version {
            return Err(format!("The download is version {version}, not {}.", release.version));
        }
        run("/usr/bin/codesign", &["--verify", "--deep", &new_app.to_string_lossy()]).map_err(|e| format!("The app's signature is broken ({e})."))?;
        let old = stage.join("previous.app");
        std::fs::rename(app, &old).map_err(|e| format!("Can't replace {}: {e}", app.display()))?;
        if let Err(e) = std::fs::rename(&new_app, app) {
            let _ = std::fs::rename(&old, app);
            return Err(format!("Can't replace {}: {e}", app.display()));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&stage);
    result
}

// ---------- reading releases and versions ----------

/// The release in GitHub's "latest release" answer, if it carries the app.
pub fn parse_release(text: &str) -> Result<Option<Release>, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| "The release server's answer is not a release.".to_string())?;
    let Some(tag) = v["tag_name"].as_str() else { return Err("The release server's answer is not a release.".into()) };
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let url = |name: &str| assets.iter().find(|a| a["name"] == name).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    let Some(zip) = url(ASSET) else { return Ok(None) };
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        zip,
        sha256: url(&format!("{ASSET}.sha256")),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
    }))
}

/// "1.2.3", "v1.2", "1.2.3-beta.1": the numbers, and whether it is a pre-release.
fn parse_version(s: &str) -> Option<(Vec<u64>, bool)> {
    let s = s.trim().trim_start_matches('v');
    let (core, pre) = match s.split_once(['-', '+']) {
        Some((core, rest)) => (core, s.as_bytes()[core.len()] == b'-' && !rest.is_empty()),
        None => (s, false),
    };
    let mut nums: Vec<u64> = core.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    while nums.len() < 3 {
        nums.push(0);
    }
    Some((nums, pre))
}

/// Whether `candidate` is a newer version than `current`. A pre-release comes before its release.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some((a, a_pre)), Some((b, b_pre))) => a > b || (a == b && b_pre && !a_pre),
        _ => false,
    }
}

/// The checksum at the start of `shasum`'s output or a checksum file, lower-case.
fn parse_checksum(text: &str) -> Option<String> {
    let hash = text.split_whitespace().next()?.to_ascii_lowercase();
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
}

// ---------- what it looks like ----------

/// The update's state for tests.
pub fn test_state(cx: &App) -> Value {
    let u = cx.global::<Updates>();
    let (status, release, error) = match &u.status {
        Status::Idle => ("idle", None, None),
        Status::Checking => ("checking", None, None),
        Status::UpToDate => ("uptodate", None, None),
        Status::Available(r) => ("available", Some(r), None),
        Status::Downloading(r) => ("downloading", Some(r), None),
        Status::Ready(r) => ("ready", Some(r), None),
        Status::Failed { release, error } => ("failed", release.as_ref(), Some(error.clone())),
    };
    let checked = u.checked.as_ref().map(|r| if r.is_ok() { "ok" } else { "failed" });
    serde_json::json!({"status": status, "version": release.map(|r| r.version.clone()), "error": error, "checked": checked, "current": current(), "app": u.app})
}

/// Whether there is something to act on: the settings button then carries a dot.
pub fn needs_attention(cx: &App) -> bool {
    matches!(cx.global::<Updates>().status, Status::Available(_) | Status::Ready(_) | Status::Failed { .. })
}

/// A button for an update: its label and what a click does.
pub type Action = (&'static str, fn(&mut App));

/// The card that offers an update and shows how it is going, or None when there is nothing to say.
pub fn banner(cx: &App) -> Option<Stateful<Div>> {
    let status = cx.global::<Updates>().status.clone();
    let (icon, tint, title, detail, action): (&'static str, theme::Token, String, String, Option<Action>) = match &status {
        Status::Idle => return None,
        Status::Checking => ("icons/refresh-cw.svg", theme::MUTED, "Checking for updates…".into(), format!("You have {}", current()), None),
        Status::UpToDate => ("icons/circle-check.svg", theme::GREEN, "Tern is up to date".into(), format!("Version {}", current()), None),
        Status::Available(r) => (
            "icons/circle-arrow-up.svg",
            theme::AMBER,
            format!("Tern {} is available", r.version),
            format!("You have {}", current()),
            Some(("Update", install)),
        ),
        Status::Downloading(r) => ("icons/download.svg", theme::AMBER, format!("Updating to {}…", r.version), "Downloading and checking it".into(), None),
        Status::Ready(r) => {
            ("icons/circle-check.svg", theme::GREEN, format!("Tern {} is installed", r.version), "Restart to use it".into(), Some(("Restart", restart)))
        }
        Status::Failed { release, error } => {
            ("icons/circle-alert.svg", theme::RED, "Update failed".into(), error.clone(), release.as_ref().map(|_| ("Retry", install as fn(&mut App))))
        }
    };
    let dismissable = matches!(status, Status::Available(_) | Status::Failed { .. });
    let tip = detail.clone();
    // Text on top at the full width of the list, the button under it: the list is narrow.
    let card = div()
        .id("update-banner")
        .relative()
        .flex()
        .flex_col()
        .gap(px(7.))
        .pl(px(10.))
        .pr(px(if dismissable { 26. } else { 10. }))
        .py(px(9.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::ca(tint, 0.4))
        .bg(theme::ca(tint, 0.1))
        .tooltip(ui::tooltip(tip))
        .child(
            div().flex().gap(px(9.)).child(div().pt(px(1.)).child(ui::icon(icon, 16.).text_color(c(tint)))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(c(theme::TEXT)).child(title))
                    .child(div().line_clamp(3).text_size(px(11.5)).text_color(c(theme::MUTED)).child(detail)),
            ),
        )
        .children(action.map(|(label, run)| {
            div().pl(px(25.)).flex().child(
                div()
                    .id("update-action")
                    .px(px(11.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(c(theme::AMBER))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(theme::ON_AMBER))
                    .hover(|s| s.bg(c(theme::AMBER_HOVER)))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run(cx)
                    })
                    .child(label),
            )
        }))
        .when(dismissable, |d| {
            d.child(
                div()
                    .id("update-later")
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|s| s.bg(c(theme::LINE_STRONG)))
                    .tooltip(ui::tooltip("Later"))
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                        later(cx)
                    })
                    .child(ui::icon("icons/close.svg", 12.)),
            )
        });
    Some(card)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use super::{is_newer, parse_checksum, parse_release, until_due};
    use std::time::{Duration, SystemTime};

    #[test]
    fn waits_by_the_clock() {
        let hour = Duration::from_secs(3600);
        let now = SystemTime::now();
        assert_eq!(until_due(now + hour / 4, now, hour), hour / 4, "a short sleep leaves the rest of the wait");
        assert_eq!(until_due(now - hour * 8, now, hour), Duration::ZERO, "a night's sleep makes it due");
        assert_eq!(until_due(now + hour * 48, now, hour), hour, "a clock set back doesn't put it off for days");
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(is_newer("0.10.0", "0.9.0"), "numbers, not text");
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(is_newer("0.3.0", "0.3.0-beta.2"), "a release comes after its pre-release");
        assert!(!is_newer("0.3.0-beta.1", "0.3.0"));
        assert!(!is_newer("nightly", "0.2.0"), "a tag that isn't a version is never newer");
    }

    #[test]
    fn reads_the_latest_release() {
        let text = r#"{"tag_name":"v0.3.0","html_url":"https://github.com/o/r/releases/tag/v0.3.0","draft":false,"prerelease":false,
            "assets":[{"name":"Tern-macos.zip.sha256","browser_download_url":"https://x/Tern-macos.zip.sha256"},
                      {"name":"Tern-macos.zip","browser_download_url":"https://x/Tern-macos.zip"}]}"#;
        let r = parse_release(text).unwrap().unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.zip, "https://x/Tern-macos.zip");
        assert_eq!(r.sha256.as_deref(), Some("https://x/Tern-macos.zip.sha256"));
        assert_eq!(parse_release(r#"{"tag_name":"v0.4.0","assets":[]}"#).unwrap(), None, "a release without the app offers nothing");
        assert_eq!(parse_release(r#"{"tag_name":"v0.4.0","prerelease":true,"assets":[]}"#).unwrap(), None);
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
        assert!(parse_release("<html>").is_err());
    }

    #[test]
    fn reads_checksums() {
        let h = "a".repeat(64);
        assert_eq!(parse_checksum(&format!("{h}  Tern-macos.zip\n")), Some(h.clone()));
        assert_eq!(parse_checksum(&h.to_uppercase()), Some(h));
        assert_eq!(parse_checksum("abc  file"), None);
        assert_eq!(parse_checksum(""), None);
    }
}
