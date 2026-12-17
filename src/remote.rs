//! Remote Access: the button at the top right, and the panel it slides in from the right. The panel gets
//! Tether onto this Mac, starts and stops it, and shows the code a phone scans (src/tether.rs does the
//! work). It lies over the terminals rather than beside them, so opening it doesn't change their size:
//! full-screen programs would draw themselves anew each time.

use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::prelude::*;
use gpui_kit::*;
use qrcodegen::{QrCode, QrCodeEcc};

use crate::terminal::links::Url;
use crate::tether::{self, Address, Failure, Job, Pairing, Phase, Running, Task as Work, Tether};
use crate::theme::{self, c};
use crate::ui;

const ICON: &str = "icons/screen-share.svg";
/// The panel's part of the window's width, and the least and most it takes.
const SHARE: f32 = 0.3;
const WIDTH: std::ops::RangeInclusive<f32> = 320. ..=460.;
const SLIDE: Duration = Duration::from_millis(220);
/// A QR code's sides, and the white edge around it, in squares, that cameras need to find it.
const QR_SIZE: f32 = 232.;
const QR_EDGE: i32 = 4;
/// Changes come several at once (a file written, then renamed): they are looked into together.
const SETTLE: Duration = Duration::from_millis(150);

/// The button. `open` while its panel shows.
pub fn button(open: bool, cx: &App) -> Stateful<Div> {
    let on = cx.global::<Tether>().on;
    ui::titlebar_button("remote-btn", ICON, "Remote Access", open)
        // As long as this Mac can be reached from outside, every window says so.
        .when(on, |d| d.child(dot()))
        .tooltip(ui::tooltip(crate::bindings::tip(
            if on { "Remote Access is on: this Mac can be opened from your phone" } else { "Open this Mac from your phone" },
            "toggleRemote",
            cx,
        )))
}

fn dot() -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(c(theme::GREEN))
}

pub enum RemoteEvent {
    Close,
}

pub struct RemotePanel {
    focus: FocusHandle,
    /// The way picked for a first start: a Tether account, or a quick link.
    account: bool,
    /// The code last shown, kept with its link so it is made once.
    qr: Option<(String, Rc<QrCode>)>,
    /// "Copied" shows on the button for a moment.
    copied: bool,
    /// Tether's state is followed only while this panel is there to show it.
    watch: Option<tether::Watch>,
    changed: UnboundedSender<()>,
    _changes: Task<()>,
    _tether: Subscription,
}

impl EventEmitter<RemoteEvent> for RemotePanel {}

impl Focusable for RemotePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RemotePanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (changed, mut changes) = unbounded();
        let task = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                cx.background_executor().timer(SETTLE).await;
                let alive = this.update(cx, |this: &mut Self, cx| {
                    if let Some(w) = &this.watch {
                        w.take();
                    }
                    tether::look(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // The folder to watch is there only once Tether has run.
        let sub = cx.observe_global::<Tether>(|this, _| this.follow());
        tether::look(cx);
        let mut panel = RemotePanel { focus: cx.focus_handle(), account: false, qr: None, copied: false, watch: None, changed, _changes: task, _tether: sub };
        panel.follow();
        panel
    }

    fn follow(&mut self) {
        if self.watch.is_none() {
            self.watch = tether::watch(self.changed.clone());
        }
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        tether::run(Work::Start { account: self.account }, cx);
    }

    pub fn pick(&mut self, account: bool, cx: &mut Context<Self>) {
        self.account = account;
        cx.notify();
    }

    /// Stop Tether, after asking: whoever is on the phone loses what they are doing.
    pub fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Running(r) = &cx.global::<Tether>().phase else { return };
        let mut detail = "Programs running in the terminals on your phone will end, and Tether won't start with this Mac any more.".to_string();
        if !r.account {
            detail += " Next time, the link will be a new one.";
        }
        let answer = window.prompt(PromptLevel::Warning, "Stop remote access?", Some(&detail), &["Stop", "Cancel"], cx);
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| tether::run(Work::Stop, cx));
            }
        })
        .detach();
    }

    pub fn copy(&mut self, link: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    // ---------- drawing ----------

    fn body(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.global::<Tether>().clone();
        match (t.job, t.failure) {
            (Some(Job { pairing: Some(pairing), .. }), _) => self.pairing(pairing, cx),
            (Some(job), _) => working(&job),
            (_, Some(failure)) => failed(failure),
            _ => match t.phase {
                Phase::Looking => column().child(text("Looking for Tether…")),
                Phase::NoHomebrew => no_homebrew(),
                Phase::Missing => missing(),
                Phase::Stopped { used: false } => self.first_start(cx),
                Phase::Stopped { used: true } => self.stopped(cx),
                Phase::Running(running) => self.running(running, cx),
            },
        }
    }

    fn first_start(&mut self, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("How should your phone connect?"))
            .child(self.way(
                false,
                "Quick link",
                "No Tether account. This Mac gets a random Cloudflare address, a new one each time it starts. You create a login on your phone the first time.",
                cx,
            ))
            .child(self.way(true, "Tether account", "Sign in once for all your computers. This Mac gets an address of its own that stays the same.", cx))
            .child(buttons().child(primary("remote-start", "Start").on_click(cx.listener(|this, _, _, cx| this.start(cx)))))
            .child(note("While it is on, this Mac can be reached from the internet, by whoever has its login."))
    }

    /// One of the two ways to connect, marked when it is the one picked.
    fn way(&self, account: bool, name: &'static str, about: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let picked = self.account == account;
        div()
            .id(name)
            .flex()
            .gap(px(10.))
            .p(px(12.))
            .rounded(px(9.))
            .border_1()
            .border_color(if picked { c(theme::BLUE) } else { theme::ca(theme::BLUE, 0.25) })
            .when(picked, |d| d.bg(theme::ca(theme::BLUE, 0.14)))
            .when(!picked, |d| d.hover(|s| s.bg(theme::ca(theme::BLUE, 0.07))))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(account, cx)))
            .child(
                div()
                    .mt(px(2.))
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if picked { c(theme::BLUE) } else { c(theme::MUTED) })
                    .when(picked, |d| d.child(div().size(px(6.)).rounded_full().bg(c(theme::BLUE)))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT_STRONG)).child(name))
                    .child(text(about)),
            )
            .into_any_element()
    }

    fn stopped(&mut self, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("Remote access is off"))
            .child(text("Start it to open this Mac from your phone. It starts the way it was set up before."))
            .child(
                buttons().child(primary("remote-start", "Start").on_click(|_, _, cx| tether::run(Work::Start { account: false }, cx))).child(
                    secondary("remote-account", "Use a Tether account").on_click(cx.listener(|_, _, _, cx| tether::run(Work::Start { account: true }, cx))),
                ),
            )
            .child(note("With a Tether account, this Mac gets an address that stays the same."))
    }

    fn running(&mut self, r: Running, cx: &mut Context<Self>) -> Div {
        let on = div().flex().items_center().gap(px(8.)).child(dot()).child(heading("Remote access is on"));
        let stop = secondary("remote-stop", "Stop").on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)));
        let Some(address) = r.address else {
            return column().child(on).child(text("Tether is getting a new link. This can take a minute.")).child(buttons().child(stop));
        };
        let sign_in = match (&r.setup_code, r.account) {
            (Some(_), _) => "Scan it with your phone's camera, then create this Mac's login with this code:",
            (None, true) => "Scan it with your phone's camera and sign in with your Tether account.",
            (None, false) => "Scan it with your phone's camera and sign in with this Mac's Tether login.",
        };
        column()
            .child(on)
            .children(self.code(&address.link))
            .child(text(sign_in))
            .children(r.setup_code.map(big_code))
            .child(div().text_size(px(12.)).text_color(c(theme::MUTED)).child(format!("{} at {}", r.name, address.host)))
            .child(self.link_buttons(address, cx).child(stop))
            .child(note("Your phone gets terminals of its own; the ones open in Tern stay here. The link doesn't answer while this Mac sleeps. Quitting Tern leaves remote access on."))
    }

    fn link_buttons(&self, address: Address, cx: &mut Context<Self>) -> Div {
        let open = address.link.clone();
        buttons()
            .child(
                primary("remote-copy", if self.copied { "Copied" } else { "Copy link" })
                    .on_click(cx.listener(move |this, _, _, cx| this.copy(address.link.clone(), cx))),
            )
            .child(secondary("remote-open", "Open").tooltip(ui::tooltip("Open it in your browser")).on_click(move |_, _, cx| browse(&open, cx)))
    }

    fn pairing(&mut self, p: Pairing, _: &mut Context<Self>) -> Div {
        let open = p.link.clone();
        column()
            .child(heading("Add this Mac to your Tether account"))
            .children(self.code(&p.link))
            .child(text("Scan it with your phone's camera, sign in or create an account, and approve this Mac. The code to check:"))
            .child(big_code(p.code))
            .child(
                buttons()
                    .child(primary("remote-open", "Open in browser").on_click(move |_, _, cx| browse(&open, cx)))
                    .child(secondary("remote-cancel", "Cancel").on_click(|_, _, cx| tether::cancel(cx))),
            )
            .child(note("The code works for 15 minutes."))
    }

    /// `link` as a QR code. Nothing when it is too long for one: the link is there to copy.
    fn code(&mut self, link: &str) -> Option<Div> {
        if self.qr.as_ref().is_none_or(|(l, _)| l != link) {
            self.qr = QrCode::encode_text(link, QrCodeEcc::Low).ok().map(|qr| (link.to_string(), Rc::new(qr)));
        }
        let (_, qr) = self.qr.as_ref()?;
        let tile = div().size(px(QR_SIZE)).flex_none().rounded(px(10.)).overflow_hidden().bg(theme::QR_LIGHT).child(squares(qr.clone()));
        Some(div().flex().justify_center().py(px(4.)).child(tile))
    }
}

impl Render for RemotePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = (f32::from(window.viewport_size().width) * SHARE).clamp(*WIDTH.start(), *WIDTH.end());
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(44.))
            .pl(px(18.))
            .pr(px(10.))
            .border_b_1()
            .border_color(theme::ca(theme::BLUE, 0.22))
            .child(ui::icon(ICON, 16.).text_color(c(theme::BLUE)))
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT_STRONG)).child("Remote Access"))
            .child(ui::icon_button("remote-close", "icons/close.svg", "Close (Esc)").on_click(cx.listener(|_, _, _, cx| cx.emit(RemoteEvent::Close))));
        div()
            .id("remote-panel")
            .track_focus(&self.focus)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(width))
            .flex()
            .flex_col()
            .occlude()
            .bg(theme::tinted(theme::RAIL, theme::BLUE, 0.16))
            .border_l_1()
            .border_color(theme::ca(theme::BLUE, 0.35))
            .shadow_lg()
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(RemoteEvent::Close);
                }
            }))
            .child(header)
            .child(div().id("remote-body").flex_1().min_h_0().overflow_y_scroll().child(self.body(cx).p(px(18.))))
            .with_animation("remote-slide", Animation::new(SLIDE).with_easing(ease_out_quint()), move |panel, t| panel.right(px(-width * (1. - t))))
    }
}

// ---------- what it says while there is nothing to pick ----------

fn missing() -> Div {
    column()
        .child(heading("Open this Mac from your phone"))
        .child(text("Tether gives your phone this Mac's projects, files and git, and new terminals. It's a separate app, so Tern installs it first."))
        .child(buttons().child(primary("remote-install", "Install Tether").on_click(|_, _, cx| tether::run(Work::Install, cx))))
        .child(note("Uses Homebrew, and installs cloudflared too, which makes the link. Nothing can be reached until you start it."))
}

fn no_homebrew() -> Div {
    column()
        .child(heading("Install Homebrew first"))
        .child(text("Tern installs Tether, the app that opens this Mac from your phone, with Homebrew. It isn't on this Mac yet. Its website has one line to run in a terminal."))
        .child(
            buttons()
                .child(primary("remote-brew", "Open brew.sh").on_click(|_, _, cx| browse("https://brew.sh", cx)))
                .child(secondary("remote-again", "Check again").on_click(|_, _, cx| tether::look(cx))),
        )
}

fn working(job: &Job) -> Div {
    let (what, about) = match job.task {
        Work::Install => ("Installing Tether…", "Homebrew is downloading it. This can take a few minutes."),
        Work::Start { .. } => ("Starting…", "A new link can take a minute to answer."),
        Work::Stop => ("Stopping…", ""),
    };
    column()
        .child(heading(what))
        .when(!about.is_empty(), |d| d.child(text(about)))
        // What the command says last, so a slow one is seen to be moving.
        .when(!job.line.is_empty(), |d| d.child(div().truncate().text_size(px(11.5)).text_color(c(theme::MUTED)).child(job.line.clone())))
}

fn failed(failure: Failure) -> Div {
    let what = match failure.task {
        Work::Install => "Tether couldn't be installed",
        Work::Start { .. } => "Remote access couldn't start",
        Work::Stop => "Remote access couldn't be stopped",
    };
    let task = failure.task;
    column().child(heading(what)).child(text(failure.text)).child(
        buttons()
            .child(primary("remote-retry", "Try again").on_click(move |_, _, cx| tether::run(task, cx)))
            .child(secondary("remote-back", "Back").on_click(|_, _, cx| tether::dismiss(cx))),
    )
}

fn browse(link: &str, cx: &mut App) {
    if let Some(url) = Url::parse(link) {
        crate::browser::open(url, cx);
    }
}

// ---------- pieces ----------

fn column() -> Div {
    div().flex().flex_col().gap(px(14.))
}

fn heading(words: &'static str) -> Div {
    div().text_size(px(15.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT_STRONG)).child(words)
}

fn text(words: impl Into<SharedString>) -> Div {
    div().text_size(px(12.5)).line_height(px(19.)).text_color(c(theme::TEXT_SOFT)).child(words.into())
}

fn note(words: &'static str) -> Div {
    div().text_size(px(11.5)).line_height(px(17.)).text_color(c(theme::MUTED)).child(words)
}

/// A code to read off the screen and type.
fn big_code(code: String) -> Div {
    div()
        .flex()
        .justify_center()
        .py(px(8.))
        .rounded(px(8.))
        .bg(theme::ca(theme::BLUE, 0.14))
        .text_size(px(19.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(theme::TEXT_STRONG))
        .child(code)
}

fn buttons() -> Div {
    div().flex().flex_wrap().gap(px(8.))
}

fn primary(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(13.))
        .py(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(c(theme::BLUE))
        .bg(c(theme::BLUE))
        .text_color(c(theme::ON_AMBER))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.bg(theme::ca(theme::BLUE, 0.85)))
        .child(label)
}

fn secondary(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(13.))
        .py(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(theme::ca(theme::BLUE, 0.4))
        .text_color(c(theme::TEXT))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(theme::ca(theme::BLUE, 0.14)))
        .child(label)
}

/// The dark squares of a QR code. Each is a whole number of the screen's pixels, and a row's neighbours
/// are one shape: a hairline between them can keep a camera from reading the code.
fn squares(qr: Rc<QrCode>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = window.scale_factor();
            let n = qr.size();
            let side = (f32::from(bounds.size.width) * scale / (n + 2 * QR_EDGE) as f32).floor() / scale;
            let inset = (f32::from(bounds.size.width) - side * n as f32) / 2.;
            let snap = |v: f32| (v * scale).round() / scale;
            let (left, top) = (snap(f32::from(bounds.origin.x) + inset), snap(f32::from(bounds.origin.y) + inset));
            for (x, y, run) in runs(&qr) {
                let at = point(px(left + x as f32 * side), px(top + y as f32 * side));
                window.paint_quad(fill(Bounds::new(at, size(px(run as f32 * side), px(side))), theme::QR_DARK));
            }
        },
    )
    .size_full()
}

/// Each row's unbroken runs of dark squares: where one starts, and how long it is.
fn runs(qr: &QrCode) -> Vec<(i32, i32, i32)> {
    let mut runs = vec![];
    for y in 0..qr.size() {
        let mut x = 0;
        while x < qr.size() {
            let run = (x..qr.size()).take_while(|&i| qr.get_module(i, y)).count() as i32;
            if run > 0 {
                runs.push((x, y, run));
            }
            x += run.max(1);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use super::runs;
    use qrcodegen::{QrCode, QrCodeEcc};

    #[test]
    fn runs_cover_the_dark_squares_and_nothing_else() {
        let qr = QrCode::encode_text("https://tether.ahabyte.com/?host=three-random-words.trycloudflare.com", QrCodeEcc::Low).unwrap();
        let mut drawn = std::collections::HashSet::new();
        for (x, y, run) in runs(&qr) {
            for i in x..x + run {
                assert!(drawn.insert((i, y)), "drawn once");
            }
            assert!(!qr.get_module(x - 1, y) && !qr.get_module(x + run, y), "a run is as long as it can be");
        }
        for y in 0..qr.size() {
            for x in 0..qr.size() {
                assert_eq!(drawn.contains(&(x, y)), qr.get_module(x, y), "{x}, {y}");
            }
        }
    }
}
