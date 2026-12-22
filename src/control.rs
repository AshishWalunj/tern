//! A local socket for the `tern <file>` command (open a file in the editor) and, when the app is
//! started with TERN_TEST=1, for automated tests (read state, type, run actions, screenshots).
//! The socket lives in the user's own data folder and is readable by the user only.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui_kit::*;
use serde_json::{Value, json};

use crate::app::{self, AppState};

pub fn socket_path() -> PathBuf {
    crate::store::data_dir().join("tern.sock")
}

type Request = (Value, oneshot::Sender<Value>);

pub fn start(cx: &mut App) {
    let path = socket_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("tern: control socket unavailable: {e}");
            return;
        }
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let (tx, mut rx) = mpsc::unbounded::<Request>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("socket"));
                let mut line = String::new();
                while reader.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                    let req: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
                    let close = req["close"].as_bool().unwrap_or(false);
                    line.clear();
                    let (rtx, rrx) = oneshot::channel();
                    if tx.unbounded_send((req, rtx)).is_err() {
                        return;
                    }
                    let reply = futures::executor::block_on(rrx).unwrap_or(json!({"error": "no reply"}));
                    let mut w = &stream;
                    if writeln!(w, "{reply}").is_err() || close {
                        return;
                    }
                }
            });
        }
    });
    let testing = testing();
    if testing {
        record_prompts(cx);
        crate::browser::record(cx);
    }
    cx.spawn(async move |cx| {
        while let Some((req, reply)) = rx.next().await {
            let resp = cx.update(|cx| handle(&req, testing, cx));
            let _ = reply.send(resp);
        }
    })
    .detach();
}

/// Whether a test drives this Tern.
pub fn testing() -> bool {
    std::env::var_os("TERN_TEST").is_some()
}

/// Whether to stay behind other apps: under a test, so a run doesn't take the keyboard from the person at the
/// Mac. Not under a benchmark (TERN_TEST=front): GPUI draws a window less often while its app isn't the active
/// one, and not at all while others cover it, so it would measure a lighter Tern than people use.
pub fn in_background() -> bool {
    std::env::var_os("TERN_TEST").is_some_and(|v| v != "front")
}

fn welcome_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.global::<AppState>().windows.iter().find(|(_, id)| id.is_none()).map(|(h, _)| *h)
}

fn workspace_views(cx: &App) -> Vec<(AnyWindowHandle, WeakEntity<crate::workspace::WorkspaceView>)> {
    cx.global::<AppState>().views.clone()
}

fn settings_state(cx: &App) -> Value {
    let s = cx.global::<crate::settings::Settings>();
    json!({
        "file": s.file, "path": crate::settings::path(), "dark": crate::theme::is_dark(),
        "accent": format!("#{:06x}", crate::theme::hex(crate::theme::AMBER)),
        "background": format!("#{:06x}", crate::theme::hex(crate::theme::BG)),
        "fontFamily": s.mono_family, "fontSize": s.font_size,
    })
}

fn handle(req: &Value, testing: bool, cx: &mut App) -> Value {
    let cmd = req["cmd"].as_str().unwrap_or("");
    let target = workspace_views(cx).into_iter().find(|(_, v)| v.upgrade().is_some());
    match cmd {
        "open" => {
            let Some(path) = req["path"].as_str().map(PathBuf::from) else { return json!({"error": "path missing"}) };
            let line = req["line"].as_u64().map(|l| l as u32);
            match target {
                Some((handle, view)) => {
                    let _ = handle.update(cx, |_, window, cx| {
                        app::raise(window, cx);
                        let _ = view.update(cx, |v, cx| v.open_path(path, line, window, cx));
                    });
                    json!({"ok": true})
                }
                None => json!({"error": "no workspace window open"}),
            }
        }
        _ if !testing => json!({"error": "unknown command"}),
        "state" => {
            let mut windows = Vec::new();
            for (handle, view) in workspace_views(cx) {
                let Some(view) = view.upgrade() else { continue };
                // What a test reads (row bounds, the accent) is as last drawn, and a window behind others may not have drawn yet.
                let _ = handle.update(cx, |_, window, cx| draw_now(window, cx));
                let mut state = view.read(cx).test_state(cx);
                state["fullScreen"] = json!(handle.update(cx, |_, window, _| window.is_fullscreen()).unwrap_or(false));
                windows.push(state);
            }
            let welcome = cx.global::<AppState>().windows.iter().filter(|(_, id)| id.is_none()).count();
            json!({"workspaces": windows, "welcome": welcome, "settings": settings_state(cx), "update": crate::update::test_state(cx), "tether": crate::tether::test_state(cx), "prompt": prompt_state(cx), "opened": crate::browser::test_state(cx)})
        }
        "prompt" => answer_prompt(req["answer"].as_str().unwrap_or(""), cx),
        "settings" => {
            // Settings as the menus change them: "theme" (dark/light/system), "detail"
            // (folder/branch/program, toggled), "projects" (left/top), "workspaces" (on/off),
            // "new_terminal_in" (tab/ask), "check" (read settings.json now), "open" (in the editor).
            let value = req["value"].as_str().unwrap_or("");
            match req["op"].as_str().unwrap_or("") {
                "theme" => app::set_theme(value, cx),
                "detail" => app::toggle_list_detail(value, cx),
                "projects" => app::set_project_list(value, cx),
                "workspaces" => app::set_workspaces(value == "on", cx),
                "new_terminal_in" => app::set_workspace_new_terminal(value, cx),
                "check" => crate::settings::check_file_now(cx),
                "open" => app::open_settings(cx),
                _ => return json!({"error": "unknown settings op"}),
            }
            settings_state(cx)
        }
        "update" => {
            // The updater, as its card and the Settings page drive it: "check", "install", "later", "restart".
            // "woke": the Mac wakes after `asleep` seconds.
            match req["op"].as_str().unwrap_or("") {
                "check" => crate::update::check(true, cx),
                "install" => crate::update::install(cx),
                "later" => crate::update::later(cx),
                "restart" => crate::update::restart(cx),
                "woke" => crate::update::test_woke(std::time::Duration::from_secs(req["asleep"].as_u64().unwrap_or(0)), cx),
                _ => return json!({"error": "unknown update op"}),
            }
            crate::update::test_state(cx)
        }
        "screenshot" if req["window"] == "welcome" => {
            let handle = welcome_window(cx);
            let path = req["path"].as_str().unwrap_or("/tmp/tern.png").to_string();
            match handle {
                Some(h) => h.update(cx, |_, window, cx| screenshot(window, &path, cx)).unwrap_or(json!({"error": "window closed"})),
                None => json!({"error": "no welcome window"}),
            }
        }
        "new_window" => {
            app::open_welcome(cx);
            json!({"ok": true})
        }
        // Every window GPUI has open, whether or not Tern still lists it.
        "windows" => json!({"open": cx.windows().len()}),
        "mouse" | "key" => {
            // Sent at window level, outside any view update, as the system would send them; to the
            // welcome window with `window: "welcome"`.
            let handle = if req["window"] == "welcome" { welcome_window(cx) } else { target.map(|(h, _)| h) };
            let Some(handle) = handle else { return json!({"error": "no such window"}) };
            let req = req.clone();
            handle.update(cx, |_, window, cx| send_input(&req, window, cx)).unwrap_or(json!({"error": "window closed"}))
        }
        "voice" | "type" | "action" | "editor_set" | "editor_bounds" | "editor_save_as" | "git_open" | "conflict" | "screenshot" | "tab" | "project"
        | "explorer" | "git" | "branch" | "settings_page" | "palette" => {
            let Some((handle, view)) = target else { return json!({"error": "no workspace window"}) };
            let req = req.clone();
            handle
                .update(cx, |_, window, cx| match cmd {
                    "screenshot" => screenshot(window, req["path"].as_str().unwrap_or("/tmp/tern.png"), cx),
                    // As the app draws a frame after each change: the palette's list is set up as it is drawn, and
                    // text is where it was last drawn.
                    "palette" | "editor_bounds" => {
                        draw_now(window, cx);
                        view.update(cx, |v, cx| v.test_command(&req, window, cx)).unwrap_or(json!({"error": "gone"}))
                    }
                    _ => view.update(cx, |v, cx| v.test_command(&req, window, cx)).unwrap_or(json!({"error": "gone"})),
                })
                .unwrap_or(json!({"error": "window closed"}))
        }
        // As macOS hands over what is dropped on the Dock icon: `urls`, file:// ones.
        "open_urls" => {
            let urls: Vec<String> = req["urls"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(String::from)).collect();
            app::open_urls(&urls, cx);
            json!({"ok": true})
        }
        "open_workspace" => {
            let id = req["id"].as_str().unwrap_or("").to_string();
            app::open_workspace(&id, None, cx);
            json!({"ok": true})
        }
        "quit" => {
            cx.quit();
            json!({"ok": true})
        }
        _ => json!({"error": "unknown command"}),
    }
}

/// A real click (`mouse`: x, y, button "left"/"right"/"middle"/"mouse4"/"mouse5", kind "click" (with `count` 2 for the second click of a
/// double-click)/"move"/"scroll" with `lines` (and `held` while a drag is held)/"drag" to `to_x`, `to_y`
/// (with `hold`, not let go until a "release" at x, y)/"file_drop" of `paths`) or key press
/// (`key`: "down", "enter", "escape"…, with `char` for the text a key types and `mods` such as
/// "cmd-shift"; "capslock" with `on`; "modifiers" for only holding `mods`, or none), in logical window pixels.
fn send_input(req: &Value, window: &mut Window, cx: &mut App) -> Value {
    draw_now(window, cx);
    let mods = req["mods"].as_str().unwrap_or("");
    let modifiers = Modifiers {
        platform: mods.contains("cmd"),
        shift: mods.contains("shift"),
        control: mods.contains("ctrl"),
        alt: mods.contains("alt"),
        ..Default::default()
    };
    if req["cmd"] == "key" {
        let key = req["key"].as_str().unwrap_or("").to_string();
        if key == "capslock" || key == "modifiers" {
            // Caps Lock turned on or off (`on`), or ⌘ and the like pressed or let go, as macOS reports them.
            let capslock = Capslock { on: req["on"] == true };
            window.dispatch_event(PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers, capslock }), cx);
            return json!({"ok": true});
        }
        let key_char = req["char"].as_str().map(String::from);
        let keystroke = Keystroke { modifiers, key, key_char };
        window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }), cx);
        return json!({"ok": true});
    }
    let position = point(px(req["x"].as_f64().unwrap_or(0.) as f32), px(req["y"].as_f64().unwrap_or(0.) as f32));
    let button = match req["button"].as_str() {
        Some("right") => MouseButton::Right,
        Some("middle") => MouseButton::Middle,
        Some("mouse4") => MouseButton::Navigate(NavigationDirection::Back),
        Some("mouse5") => MouseButton::Navigate(NavigationDirection::Forward),
        _ => MouseButton::Left,
    };
    // `held`: the left button is still down from a "drag" with `hold`, as when the wheel turns mid-drag.
    let held = (req["held"] == true).then_some(MouseButton::Left);
    // A drag from another app reaches Tern with no mouse move before it: the button is down over there.
    if req["kind"] != "file_drop" {
        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: held, modifiers }), cx);
    }
    if req["kind"] == "drag" {
        // Press at x, y, move in steps with the button held, release at to_x, to_y.
        let to = point(px(req["to_x"].as_f64().unwrap_or(0.) as f32), px(req["to_y"].as_f64().unwrap_or(0.) as f32));
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }), cx);
        for i in 1..=8 {
            let p = position + (to - position) * (i as f32 / 8.);
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(button), modifiers }), cx);
        }
        // With `hold`, the button stays down (a screenshot then shows the drag) until a "release".
        if req["hold"] != true {
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: to, modifiers, click_count: 1 }), cx);
        }
        return json!({"ok": true});
    }
    if req["kind"] == "release" {
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }), cx);
        return json!({"ok": true});
    }
    if req["kind"] == "file_drop" {
        // Files dragged in from another app (Finder) and dropped at x, y (with `hold`, kept there until a
        // "file_leave" takes them out of the window again).
        let paths: Vec<std::path::PathBuf> = req["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(Into::into)).collect();
        let paths = ExternalPaths(paths.into_iter().collect());
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Pending { position }), cx);
        if req["hold"] != true {
            // Deferred, so it is an event of its own, as each of these is from macOS. What GPUI turns a
            // drop (`FileDropEvent::Submit`) into, less its bringing Tern to the front: a test run
            // shouldn't take the keyboard from the person at the Mac.
            window.defer(cx, move |window, cx| {
                let up = MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 };
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            });
        }
        return json!({"ok": true});
    }
    if req["kind"] == "file_leave" {
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Exited), cx);
        return json!({"ok": true});
    }
    if req["kind"] == "scroll" {
        // Wheel notches: positive `lines` scrolls up (towards older output), as a mouse wheel does.
        let lines = req["lines"].as_f64().unwrap_or(1.) as f32;
        let delta = ScrollDelta::Lines(point(0., lines));
        window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta, modifiers, ..Default::default() }), cx);
        return json!({"ok": true});
    }
    if req["kind"] != "move" {
        let click_count = req["count"].as_u64().unwrap_or(1) as usize;
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }), cx);
    }
    json!({"ok": true})
}

/// Draws the window's current state now. Pointer hit-testing, key routing and screenshots all use the
/// last drawn frame, and a test window behind other windows may not have drawn the latest changes yet.
fn draw_now(window: &mut Window, cx: &mut App) {
    window.draw(cx).clear(cx);
}

// ---------- questions Tern asks, in tests ----------

/// In tests, a question Tern asks (restart now? quit without saving?) is put in its window rather
/// than in a macOS sheet, which a test can neither see nor answer. It is noted here until it is
/// answered: `state` shows it and `prompt` answers it.
#[derive(Default)]
struct TestPrompts(Vec<TestPrompt>);

impl Global for TestPrompts {}

struct TestPrompt {
    message: String,
    detail: Option<String>,
    answers: Vec<String>,
    view: Entity<PromptCover>,
}

/// Covers the window while a question is open, as a sheet does, so clicks don't reach what is under it.
struct PromptCover {
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for PromptCover {}

impl Focusable for PromptCover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PromptCover {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus).occlude()
    }
}

fn record_prompts(cx: &mut App) {
    cx.set_global(TestPrompts::default());
    cx.set_prompt_builder(|_, message: &str, detail: Option<&str>, answers: &[PromptButton], handle: PromptHandle, window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| PromptCover { focus: cx.focus_handle() });
        let answers = answers.iter().map(|a| a.label().to_string()).collect();
        cx.global_mut::<TestPrompts>().0.push(TestPrompt { message: message.into(), detail: detail.map(Into::into), answers, view: view.clone() });
        handle.with_view(view, window, cx)
    });
}

fn prompt_state(cx: &App) -> Value {
    let open = cx.try_global::<TestPrompts>().and_then(|p| p.0.last());
    open.map_or(Value::Null, |p| json!({"message": p.message, "detail": p.detail, "answers": p.answers}))
}

/// Press the button labelled `answer` in the open question.
fn answer_prompt(answer: &str, cx: &mut App) -> Value {
    let Some(prompts) = cx.try_global::<TestPrompts>() else { return json!({"error": "no question is open"}) };
    let Some(open) = prompts.0.last() else { return json!({"error": "no question is open"}) };
    let Some(ix) = open.answers.iter().position(|a| a == answer) else { return json!({"error": format!("no {answer:?} in {:?}", open.answers)}) };
    let view = open.view.clone();
    cx.global_mut::<TestPrompts>().0.pop();
    view.update(cx, |_, cx| cx.emit(PromptResponse(ix)));
    json!({"ok": true})
}

#[cfg(feature = "test-support")]
fn screenshot(window: &mut Window, path: &str, cx: &mut App) -> Value {
    draw_now(window, cx);
    match window.render_to_image() {
        Ok(img) => match img.save(path) {
            Ok(()) => json!({"ok": true, "path": path}),
            Err(e) => json!({"error": e.to_string()}),
        },
        Err(e) => json!({"error": e.to_string()}),
    }
}

#[cfg(not(feature = "test-support"))]
fn screenshot(_: &mut Window, _: &str, _: &mut App) -> Value {
    json!({"error": "build with --features test-support for screenshots"})
}
