//! Small building blocks shared by the views.

use std::ops::Range;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::terminal::status::{Status, Tally};
use crate::theme::{self, c};

/// A monochrome icon from the bundled set (Lucide), drawn in the current text colour.
pub fn icon(path: &'static str, size: f32) -> Svg {
    svg().path(path).size(px(size)).flex_none().text_color(currentcolor())
}

/// SVG icons take the colour of their element; this keeps them in step with the text around them.
fn currentcolor() -> Hsla {
    c(theme::MUTED)
}

/// Goes last in each place that takes files from Finder: a tint and an edge in the accent, over what the
/// place shows, while files are over it. There is no element for it unless something is being dragged.
pub fn drop_light(cx: &App) -> Option<Div> {
    cx.has_active_drag().then(|| {
        div().absolute().inset_0().drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::ca(theme::AMBER, 0.16)).border_2().border_color(c(theme::AMBER)))
    })
}

/// Files from another app are over the window. After a key press GPUI takes nothing to be under the pointer until
/// the mouse moves, and it doesn't count these files as the mouse: typing and then dragging a screenshot in dropped
/// it on nothing, until the pointer had been over Tern once. This sends the move it waits for.
pub fn notice_pointer(e: &MouseMoveEvent, window: &mut Window, cx: &mut App) {
    if window.last_input_was_keyboard() {
        let e = e.clone();
        // Deferred: the window is still handling the event this came with.
        window.defer(cx, move |window, cx| {
            window.dispatch_event(PlatformInput::MouseMove(e), cx);
        });
    }
}

pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A 26-pixel square icon button with a tooltip.
pub fn icon_button(id: impl Into<ElementId>, path: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(26.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(c(theme::MUTED))
        .hover(|s| s.bg(c(theme::RAISED)).text_color(c(theme::TEXT)))
        .child(svg().path(path).size(px(16.)).text_color(c(theme::MUTED)))
        .tooltip(tooltip(label))
}

/// A labelled button in the title bar (Files, Git, Remote Access); `on` while its panel or card shows.
pub fn titlebar_button(id: &'static str, icon: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px(px(11.))
        .rounded(px(7.))
        .border_1()
        .border_color(if on { c(theme::LINE_STRONG) } else { Hsla::transparent_black() })
        .when(on, |d| d.bg(c(theme::RAISED)))
        .text_color(if on { c(theme::TEXT) } else { c(theme::MUTED) })
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(c(theme::RAISED)).text_color(c(theme::TEXT)))
        .child(self::icon(icon, 16.).text_color(if on { c(theme::AMBER) } else { c(theme::MUTED) }))
        .child(label)
}

/// The header row at the top of the Files and Git panels.
pub fn panel_header(title: impl IntoElement, actions: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .min_h(px(38.))
        .pl(px(13.))
        .pr(px(6.))
        .border_b_1()
        .border_color(c(theme::LINE))
        .child(div().flex_1().min_w_0().child(title))
        .child(actions)
}

/// Tern's mark: its name in the terminal's font and a cursor, `size` high. The name takes the text
/// colour around it.
pub fn wordmark(size: f32, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .font_family(cx.global::<crate::settings::Settings>().mono_family.clone())
        .text_size(px(size))
        .font_weight(FontWeight::BOLD)
        .child("tern")
        .child(div().w(px(size * 0.565)).h(px(size * 0.913)).ml(px(size * 0.065)).bg(c(theme::AMBER)))
}

/// A bordered button with a text label.
pub fn text_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(c(theme::LINE_STRONG))
        .bg(c(theme::RAISED))
        .text_color(c(theme::TEXT))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.border_color(c(theme::BORDER_HOVER)))
        .child(label.into())
}

pub fn small_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(9.))
        .py(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(c(theme::LINE_STRONG))
        .bg(c(theme::RAISED))
        .text_size(px(12.))
        .text_color(c(theme::TEXT))
        .hover(|s| s.border_color(c(theme::BORDER_HOVER)))
        .child(label.into())
}

/// A thin line between two areas.
pub fn splitter_line() -> Div {
    div().w(px(1.)).h_full().flex_none().bg(c(theme::LINE))
}

/// A dot for what a terminal's program says it is doing: filled while that goes on, a ring once it
/// is over. It stays still: each step of an animation draws the whole window again.
fn status_dot(status: Status) -> Option<Div> {
    let color = match status {
        Status::Idle => return None,
        Status::Working => theme::BLUE,
        Status::Waiting => theme::ORANGE,
        Status::Done => theme::GREEN,
        Status::Failed => theme::RED,
    };
    let dot = div().size(px(7.)).flex_none().rounded_full();
    Some(if status.is_over() { dot.border(px(1.5)).border_color(c(color)) } else { dot.bg(c(color)) })
}

/// The dots of a project's terminals, or of one, or None when none has anything to show.
pub fn status_dots(tally: Tally) -> Option<Div> {
    let total = tally.total();
    if total == 0 {
        return None;
    }
    let each = total <= Tally::MOST_DOTS;
    let states = tally.0.into_iter().filter(|(_, n)| *n > 0);
    Some(div().flex().flex_none().items_center().gap(px(3.)).children(states.flat_map(move |(status, n)| {
        let count = (!each).then(|| div().text_size(px(10.5)).line_height(px(9.)).text_color(c(theme::MUTED)).child(n.to_string()));
        (0..if each { n } else { 1 }).filter_map(move |_| status_dot(status)).chain(count)
    })))
}

/// A draggable divider between panels.
pub fn splitter(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(5.))
        .h_full()
        .flex_none()
        .flex()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .group(id)
        .child(div().w(px(1.)).h_full().bg(c(theme::LINE)).group_hover(id, |s| s.bg(theme::ca(theme::AMBER, 0.5))))
}

/// What follows the pointer while a row is dragged: a label just below and to the right of the
/// pointer, so it does not cover the mark showing where the row would go.
pub struct DragLabel {
    text: String,
    /// Where the pointer is in the view (GPUI draws it where the row was grabbed).
    at: Point<Pixels>,
}

impl DragLabel {
    /// `at`: where the row was grabbed, as `on_drag` passes it.
    pub fn new(text: String, at: Point<Pixels>) -> Self {
        DragLabel { text, at }
    }
}

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.at.x + px(14.)).pt(self.at.y + px(10.)).child(
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(c(theme::RAISED))
                .border_1()
                .border_color(c(theme::LINE_STRONG))
                .text_size(px(12.))
                .text_color(c(theme::TEXT))
                .child(self.text.clone()),
        )
    }
}

/// Rows of one height, of which only those on screen are built: with a row for each of 6,000 changed
/// files, every frame the window drew took over 60 ms, and a terminal draws one for each line it
/// prints (issue #88). `uniform_list` does this for a list that scrolls by itself. This one is as tall
/// as all its rows and scrolls with what is around it (a header above it, other repositories' blocks),
/// and builds the rows the scrolling element around it shows.
pub struct Rows {
    id: ElementId,
    count: usize,
    row_height: f32,
    render: RenderRows,
}

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

/// `count` rows, each `row_height` high. `render` builds the rows of a range, one element for each.
/// A row is laid out on its own, so it sets its own width (`w_full`) to be as wide as the list.
pub fn rows(
    id: impl Into<ElementId>,
    count: usize,
    row_height: f32,
    render: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> Rows {
    Rows { id: id.into(), count, row_height, render: Box::new(render) }
}

/// Which of `count` rows, each `row_height` high and stacked down from `top`, show between `from` and `to`.
fn rows_between(count: usize, row_height: f32, top: f32, from: f32, to: f32) -> Range<usize> {
    if row_height <= 0. || to <= from {
        return 0..0;
    }
    // A negative number becomes 0 as a usize: rows that start below `from`.
    let first = (((from - top) / row_height).floor() as usize).min(count);
    let last = (((to - top) / row_height).ceil() as usize).min(count);
    first..last.max(first)
}

impl Element for Rows {
    type RequestLayoutState = ();
    /// The rows built for this frame.
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(self.row_height * self.count as f32).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        // What the scrolling element around the rows shows of the window.
        let shown = window.content_mask().bounds;
        let range = rows_between(self.count, self.row_height, bounds.top().into(), shown.top().into(), shown.bottom().into());
        let mut rows = (self.render)(range.clone(), window, cx);
        let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(px(self.row_height)));
        for (row, ix) in rows.iter_mut().zip(range) {
            row.layout_as_root(space, window, cx);
            row.prepaint_at(point(bounds.left(), bounds.top() + px(self.row_height * ix as f32)), window, cx);
        }
        rows
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rows: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

/// Up to two letters for a project's square in the collapsed list: the first letters of its first two
/// words ("demo-app" → "DA"), or the first two of a one-word name ("tern" → "Te").
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let first = |w: &str| w.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    match words.as_slice() {
        [] => "?".into(),
        [one] => first(one) + &one.chars().nth(1).map(|c| c.to_lowercase().collect::<String>()).unwrap_or_default(),
        [a, b, ..] => first(a) + &first(b),
    }
}

/// The colour of a square whose project has none of its own: picked from the name, so it stays the same.
pub fn name_color(name: &str) -> theme::Token {
    const COLORS: [theme::Token; 8] = [theme::BLUE, theme::GREEN, theme::VIOLET, theme::CYAN, theme::PINK, theme::ORANGE, theme::YELLOW, theme::RED];
    let sum = name.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    COLORS[sum % COLORS.len()]
}

#[cfg(test)]
mod tests {
    use super::{initials, name_color, rows_between};

    #[test]
    fn only_the_rows_on_screen() {
        // 1,000 rows of 26, from 100 down; the area around them shows 100 to 400.
        assert_eq!(rows_between(1000, 26., 100., 100., 400.), 0..12, "a row cut by the lower edge counts");
        // Scrolled 2,600 up: the rows start above the area.
        assert_eq!(rows_between(1000, 26., -2500., 100., 400.), 100..112);
        assert_eq!(rows_between(1000, 26., -2513., 100., 400.), 100..113, "and one cut by the upper edge");
        // A header above the rows takes part of the area.
        assert_eq!(rows_between(1000, 26., 130., 100., 400.), 0..11);
        assert_eq!(rows_between(5, 26., 100., 100., 400.), 0..5, "no more rows than there are");
        // Scrolled past, not reached yet, or nothing shown at all.
        assert_eq!(rows_between(5, 26., -1000., 100., 400.), 5..5);
        assert_eq!(rows_between(1000, 26., 900., 100., 400.), 0..0);
        assert_eq!(rows_between(1000, 26., 100., 300., 300.), 0..0);
        assert_eq!(rows_between(1000, 0., 100., 100., 400.), 0..0);
    }

    #[test]
    fn initials_for_squares() {
        assert_eq!(initials("demo-app"), "DA");
        assert_eq!(initials("tern"), "Te");
        assert_eq!(initials("my project notes"), "MP", "two letters at most");
        assert_eq!(initials("x"), "X");
        assert_eq!(initials("  _blog_ "), "Bl", "separators around a word are skipped");
        assert_eq!(initials("ümlaut"), "Üm");
        assert_eq!(initials("--"), "?");
    }

    #[test]
    fn a_name_keeps_its_colour() {
        assert!(name_color("tern") == name_color("tern"));
        let all: std::collections::HashSet<usize> = ["api", "web", "docs", "infra", "mobile", "blog"].iter().map(|n| name_color(n) as usize).collect();
        assert!(all.len() > 2, "different names get different colours");
    }
}
