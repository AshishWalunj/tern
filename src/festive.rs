//! A short Christmas greeting when Tern starts, from December 20 to 26: Santa's sleigh flies across the
//! first window dropping presents while snow falls, for about six seconds; then it is gone from the
//! window. Clicks and keys go through to what is underneath. With Reduce motion on it doesn't show, as it is
//! nothing but motion.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::theme;

/// How long it plays.
const LENGTH: Duration = Duration::from_millis(6000);
/// The flight's timings below are written for a 3.6 s greeting and stretched to LENGTH, so it can be
/// slowed or sped up here alone.
const STORY: f32 = 3.6;
const FLAKES: usize = 30;
/// The sleigh's size on screen (its picture is drawn at twice this, for Retina screens).
const SLEIGH: (f32, f32) = (320., 127.5);
const GIFT: (f32, f32) = (34., 30.);
/// When each present drops, in seconds, its paper, and how far it drifts sideways as it falls.
const DROPS: [(f32, &str, f32); 3] = [(0.75, "#2e7d4f", -14.), (1.15, "#e5483b", 10.), (1.55, "#3f7fd0", -6.)];

struct Festive {
    /// The greeting not yet shown this launch, and whether it moves (sleigh, presents, snow).
    pending: Option<bool>,
    /// A window is showing it (for tests).
    showing: bool,
}

impl Global for Festive {}

/// Decide at start whether this launch greets. Tests see it only with TERN_FESTIVE=1, so their windows
/// stay the same whatever the date; TERN_FESTIVE=0 turns it off.
pub fn init(cx: &mut App) {
    let due = match std::env::var("TERN_FESTIVE").as_deref() {
        Ok("1") => true,
        Ok(_) => false,
        Err(_) => !crate::control::testing() && today().is_some_and(|(month, day)| due(month, day)),
    };
    cx.set_global(Festive { pending: (due && !reduce_motion()).then_some(true), showing: false });
}

/// December 20 to 26.
fn due(month: u32, day: u32) -> bool {
    month == 12 && (20..=26).contains(&day)
}

/// Today's month (1-12) and day, by the Mac's clock and time zone.
fn today() -> Option<(u32, u32)> {
    // SAFETY: `time` and `localtime_r` only write to the struct given; a zeroed `tm` is valid.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return None;
        }
        Some((tm.tm_mon as u32 + 1, tm.tm_mday as u32))
    }
}

/// macOS's Accessibility → Display → Reduce motion.
// ponytail: one `defaults` run (~20 ms), and only on the seven days the greeting is due; an AppKit call if it ever runs more often.
fn reduce_motion() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

/// The greeting for the window being made, if it is the first since Tern started: whether it moves. The window drops it into `slot` and calls this; it is cleared again once it has played.
pub fn claim<V: 'static>(cx: &mut Context<V>, slot: fn(&mut V) -> &mut Option<bool>) -> Option<bool> {
    let snow = cx.global_mut::<Festive>().pending.take()?;
    cx.global_mut::<Festive>().showing = true;
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(LENGTH + Duration::from_millis(500)).await;
        let _ = this.update(cx, |view, cx| {
            *slot(view) = None;
            cx.global_mut::<Festive>().showing = false;
            cx.notify();
        });
    })
    .detach();
    Some(snow)
}

pub fn test_state(cx: &App) -> bool {
    cx.try_global::<Festive>().is_some_and(|f| f.showing)
}

/// The same pseudo-random number in 0..1 for the same flake and property, so every frame agrees.
fn rand(i: usize, k: usize) -> f32 {
    let h = (i as u64 + 1).wrapping_mul(2_654_435_761) ^ (k as u64 + 7).wrapping_mul(40_503);
    (h % 10_007) as f32 / 10_007.
}

/// The sleigh, and a present in each paper, decoded once and kept for the next launch's window too.
fn pictures() -> &'static (Arc<Image>, Vec<Arc<Image>>) {
    static PICTURES: OnceLock<(Arc<Image>, Vec<Arc<Image>>)> = OnceLock::new();
    PICTURES.get_or_init(|| {
        let svg = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()));
        let gift = include_str!("../assets/festive/gift.svg");
        (svg(include_bytes!("../assets/festive/sleigh.svg")), DROPS.iter().map(|(_, paper, _)| svg(gift.replace("{paper}", paper).as_bytes())).collect())
    })
}

/// Where the sleigh is `secs` into the greeting: how far across and down the window its top-left corner is, as
/// fractions (the left edge is offset by the sleigh's width, so 0 is just off the left side). It arcs up and
/// down through the top of the window, easing in and out, between 0.1 s and 2.9 s.
fn sleigh_at(secs: f32) -> (f32, f32) {
    let u = ((secs - 0.1) / 2.8).clamp(0., 1.);
    let s = u * u * (3. - 2. * u);
    // A curve from the start through the middle point to the end.
    let (start, mid, end) = ((0., 0.30), (0.62, 0.06), (1.6, 0.16));
    let ctrl = |a: f32, m: f32, b: f32| 2. * m - (a + b) / 2.;
    let at = |a: f32, m: f32, b: f32| (1. - s) * (1. - s) * a + 2. * (1. - s) * s * ctrl(a, m, b) + s * s * b;
    (at(start.0, mid.0, end.0), at(start.1, mid.1, end.1))
}

/// Over the whole window, on top; it takes no clicks, so they reach what is underneath.
pub fn overlay(motion: bool) -> AnyElement {
    let flake = if theme::is_dark() { theme::ca(theme::TEXT_STRONG, 0.7) } else { theme::ca(theme::BLUE, 0.5) };
    let (sleigh, gifts) = pictures();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .with_animation("festive", Animation::new(LENGTH), move |d, t| {
            let secs = t * STORY;
            // Snow: in over the first fifth, out over the last fifth.
            let fade = (t * 5.).min((1. - t) * 5.).clamp(0., 1.);
            let flakes = (0..FLAKES).filter(|_| motion).map(move |i| {
                let size = 2.5 + rand(i, 0) * 3.5;
                let y = -0.15 + rand(i, 2) * 0.4 + t * (0.7 + rand(i, 1) * 0.6);
                let x = rand(i, 3) + 0.015 * (t * 6.3 * (1. + rand(i, 4)) + rand(i, 5) * 6.3).sin();
                let mut color = flake;
                color.a *= fade * (0.5 + rand(i, 6) * 0.5);
                div().absolute().left(relative(x)).top(relative(y)).size(px(size)).rounded_full().bg(color)
            });
            // Each present leaves the back of the sleigh, falls about 300 px drifting a little, and fades as it lands.
            let presents = DROPS.iter().zip(gifts.iter().cloned()).filter(|_| motion).filter_map(move |(&(at, _, drift), gift)| {
                let p = (secs - at) / 1.6;
                if !(0. ..=1.).contains(&p) {
                    return None;
                }
                let (x, y) = sleigh_at(at);
                let fall = p * p * 300.;
                let alpha = (p * 10.).min((1. - p) * 5.).clamp(0., 1.);
                let shrink = if p > 0.8 { 1. - (p - 0.8) * 3. } else { 1. };
                Some(
                    img(gift)
                        .absolute()
                        .left(relative(x))
                        .top(relative(y))
                        .ml(px(-SLEIGH.0 + 10. + drift * p))
                        .mt(px(SLEIGH.1 * 0.35 + fall))
                        .w(px(GIFT.0 * shrink))
                        .h(px(GIFT.1 * shrink))
                        .opacity(alpha),
                )
            });
            let (sx, sy) = sleigh_at(secs);
            let flying = motion && (0.1..2.9).contains(&secs);
            d.children(flakes).children(presents).when(flying, |d| {
                d.child(img(sleigh.clone()).absolute().left(relative(sx)).top(relative(sy)).ml(px(-SLEIGH.0)).w(px(SLEIGH.0)).h(px(SLEIGH.1)))
            })
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's own `test` attribute would come with it.
    use super::{FLAKES, due, rand, sleigh_at};

    #[test]
    fn due_only_the_week_around_christmas() {
        assert!(!due(12, 19));
        assert!(due(12, 20));
        assert!(due(12, 25));
        assert!(due(12, 26));
        assert!(!due(12, 27));
        assert!(!due(1, 22), "the right day in another month");
    }

    #[test]
    fn sleigh_crosses_the_window_through_the_top() {
        assert_eq!(sleigh_at(0.), (0., 0.30), "it starts just off the left side");
        let (x, _) = sleigh_at(3.5);
        assert!(x > 1.4, "and ends past the right side, whatever the window's width ({x})");
        let (x, y) = sleigh_at(1.5);
        assert!((0.5..0.75).contains(&x) && y < 0.1, "halfway, it is in the middle near the top ({x}, {y})");
    }

    #[test]
    fn flakes_are_the_same_every_frame() {
        assert_eq!(rand(3, 1), rand(3, 1));
        assert!((0..FLAKES).all(|i| (0. ..1.).contains(&rand(i, 2))));
        assert_ne!(rand(0, 0), rand(1, 0));
    }
}
