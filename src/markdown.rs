//! A Markdown file shown formatted, in its tab and in place of its source. The document is a list of
//! its top-level blocks, and each is drawn by a TextView of GPUI Kit only while it is near the
//! screen. This decides what a TextView gets: a text its parser can read, pictures only from this
//! Mac, and links that open a file in Tern or a page in the browser and never run anything.

use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use ::markdown::mdast::Node;
use ::markdown::{ParseOptions, to_mdast};
use gpui_kit::base::TextSelection;
use gpui_kit::component::Rope;
use gpui_kit::component::input::{Copy, EditorState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::format::run_with_timeout;
use crate::theme::{self, c};

/// Edits closer together than this are read and drawn once.
const SETTLE: Duration = Duration::from_millis(100);
/// The widest a line of text gets, and the least space beside it.
const COLUMN: f32 = 760.;
const MARGIN: f32 = 28.;
/// The space above the first block and below the last.
const ENDS: f32 = 14.;
/// How far off the screen blocks are drawn, so a picture is there before it is seen.
const AHEAD: Pixels = px(500.);
/// Blocks off the screen kept, in case it scrolls back.
const KEPT: usize = 12;
/// The longest document read, in bytes: the parser takes 1 s for 1 MB, and more than twice that for two.
const MAX_TEXT: usize = 2 * 1024 * 1024;
/// Some documents take the parser far longer than their length.
const TOO_LONG: Duration = Duration::from_secs(15);
/// Blocks inside blocks shown at most. Each level takes a piece of the stack while it is drawn:
/// lists 128 deep used up 2 MB of it, which would end Tern.
const MAX_DEPTH: usize = 64;
/// The longest block drawn, in bytes: all of a block is laid out at once. None of 1,500 READMEs and
/// change logs of Rust crates has one this long.
const MAX_BLOCK: usize = 40 * 1024;
/// A bulleted list longer than this, in bytes, is drawn item by item.
const LONG_LIST: usize = 4 * 1024;

pub enum RenderedEvent {
    OpenFile(PathBuf),
    /// A link that leads nowhere, to say so.
    Problem(String),
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["md", "markdown", "mdx"].iter().any(|md| e.eq_ignore_ascii_case(md)))
}

pub struct Rendered {
    editor: Entity<EditorState>,
    /// Where relative links and pictures start from.
    folder: PathBuf,
    focus: FocusHandle,
    /// The editor's text as last read.
    text: Option<Rope>,
    /// The editor has changed since, perhaps only its cursor.
    stale: bool,
    reading: Option<Task<()>>,
    failed: bool,
    document: Document,
    list: ListState,
    /// The blocks near the screen, by their place in the document.
    near: HashMap<usize, Entity<TextViewState>>,
    /// The pictures in them, by the address the document gives them, with the last block each is in.
    pictures: HashMap<String, (usize, ImageCacheItem)>,
    held: Option<Held>,
    /// Web addresses a test's clicks would have opened.
    opened: Vec<String>,
    _edits: Subscription,
}

/// The heights of the blocks on screen when it was hidden. They keep them while their pictures load
/// again: a picture has no size until then, and the text would jump, or the list lose its place.
struct Held {
    heights: HashMap<usize, Pixels>,
    /// It has been drawn since, so the pictures it needs are loading.
    drawn: bool,
}

impl EventEmitter<RenderedEvent> for Rendered {}

impl Rendered {
    pub fn new(editor: Entity<EditorState>, folder: PathBuf, cx: &mut Context<Self>) -> Self {
        // Covers typing, undo, formatting and reloads: not all of them send a change event.
        let _edits = cx.observe(&editor, |this, _, cx| {
            this.stale = true;
            cx.notify();
        });
        cx.on_release(|this, cx| this.keep(0..0, None, cx)).detach();
        Rendered {
            editor,
            folder,
            focus: cx.focus_handle(),
            text: None,
            stale: true,
            reading: None,
            failed: false,
            document: Document::default(),
            list: ListState::new(0, ListAlignment::Top, AHEAD),
            near: HashMap::new(),
            pictures: HashMap::new(),
            held: None,
            opened: vec![],
            _edits,
        }
    }

    /// Read the editor's text again if it changed. Only drawing calls this, so a document nobody
    /// sees costs nothing, and one reading at a time is enough: the next starts when it is drawn.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if !self.stale || self.reading.is_some() {
            return;
        }
        self.stale = false;
        let now = self.editor.read(cx).text();
        if self.text.as_ref().is_some_and(|text| *text == now.slice(..)) {
            return;
        }
        let first = self.text.is_none();
        self.reading = Some(cx.spawn(async move |this, cx| {
            if !first {
                cx.background_executor().timer(SETTLE).await;
            }
            let Ok(document) = this.update(cx, |this, cx| {
                let text = this.editor.read(cx).text().clone();
                let source = text.to_string();
                this.stale = false;
                this.text = Some(text);
                let folder = this.folder.clone();
                cx.background_spawn(async move { read_apart(&source, &folder) })
            }) else {
                return;
            };
            let document = document.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.failed = document.is_none();
                this.show(document.unwrap_or_default());
                cx.notify();
            });
        }));
    }

    /// Replace the blocks that changed. The others stay as they are, with their place on screen.
    fn show(&mut self, document: Document) {
        let (old, new) = (&self.document.blocks, &document.blocks);
        let before = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let after = old[before..].iter().rev().zip(new[before..].iter().rev()).take_while(|(a, b)| a == b).count();
        let (old_end, new_end) = (old.len() - after, new.len() - after);
        let top = self.list.logical_scroll_top();
        self.list.splice(before..old_end, new_end - before);
        // The list would go to the start of what changed, or to the end if it was empty.
        if top.item_ix < old_end || old.is_empty() {
            self.list.scroll_to(top);
        }
        // A guess at the height of the blocks not drawn yet, for the scrollbar.
        let lines: usize = new.iter().map(|b| b.source.lines().count()).sum();
        let _ = self.list.clone().with_uniform_item_height(px(lines as f32 * 20. / new.len().max(1) as f32));
        let place = |ix: usize| if ix < before { Some(ix) } else { (ix >= old_end).then(|| ix - old_end + new_end) };
        self.near = std::mem::take(&mut self.near).into_iter().filter_map(|(ix, b)| Some((place(ix)?, b))).collect();
        if let Some(held) = &mut self.held {
            held.heights = std::mem::take(&mut held.heights).into_iter().filter_map(|(ix, height)| Some((place(ix)?, height))).collect();
        }
        self.document = document;
    }

    // ---------- drawing ----------

    fn block(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(block) = self.document.blocks.get(ix) else { return div().into_any_element() };
        let last = ix + 1 == self.document.blocks.len();
        let state = self.near.entry(ix).or_insert_with(|| cx.new(|cx| TextViewState::markdown(&block.source, cx)));
        let (this, links) = (cx.weak_entity(), cx.weak_entity());
        let view = TextView::new(state)
            .image_source(move |url| {
                let (this, url) = (this.clone(), url.to_string());
                ImageSource::from(move |window: &mut Window, cx: &mut App| this.update(cx, |this, cx| this.picture(ix, &url, window, cx)).ok().flatten())
            })
            .on_link_click(move |url, event, _, cx| {
                if !event.is_right_click() {
                    let _ = links.update(cx, |this, cx| this.follow(url, cx));
                }
            });
        let held = self.held.as_ref().and_then(|held| held.heights.get(&ix));
        div().pt(px(block.above)).when(last, |d| d.pb(px(ENDS))).when_some(held, |d, height| d.min_h(*height)).child(view).into_any_element()
    }

    /// A picture's pixels, once loaded: only the document's own, so nothing is fetched.
    fn picture(&mut self, ix: usize, url: &str, window: &mut Window, cx: &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let Some(path) = self.document.pictures.get(url) else { return Some(Err(ImageCacheError::Asset("not drawn".into()))) };
        let load = || (ix, ImageCacheItem::new(&Resource::from(path.clone()), cx));
        let (last, picture) = self.pictures.entry(url.to_string()).or_insert_with(load);
        *last = ix;
        picture.use_image(window)
    }

    /// Free the blocks and pictures outside `blocks`.
    fn keep(&mut self, blocks: Range<usize>, window: Option<&mut Window>, cx: &mut App) {
        self.near.retain(|ix, _| blocks.contains(ix));
        self.keep_pictures(blocks, window, cx);
    }

    /// Free its pictures while it isn't on screen: they load again once it is drawn. Its blocks stay,
    /// with the text selected in them.
    pub fn hide(&mut self, window: &mut Window, cx: &mut App) {
        if self.pictures.is_empty() {
            return;
        }
        let heights = self.near.keys().filter_map(|ix| Some((*ix, self.list.bounds_for_item(*ix)?.size.height))).collect();
        self.held = Some(Held { heights, drawn: false });
        self.keep_pictures(0..0, Some(window), cx);
    }

    /// Let the blocks have their own heights once the pictures drawn since it was hidden are there.
    fn let_go(&mut self) {
        let loaded = self.pictures.values().all(|(_, picture)| picture.get().is_some());
        match &mut self.held {
            Some(held) if !held.drawn => held.drawn = true,
            held if loaded => *held = None,
            _ => {}
        }
    }

    /// Free the pictures outside `blocks`. A screenshot takes 40 MB, half of it on the GPU, and GPUI
    /// would keep both.
    fn keep_pictures(&mut self, blocks: Range<usize>, mut window: Option<&mut Window>, cx: &mut App) {
        self.pictures.retain(|_, (ix, picture)| {
            let keep = blocks.contains(ix);
            if !keep && let Some(Ok(image)) = picture.get() {
                cx.drop_image(image, window.as_deref_mut());
            }
            keep
        });
    }

    /// The blocks on screen when it was last drawn, and a few around them.
    fn around(&self) -> Range<usize> {
        let top = self.list.logical_scroll_top().item_ix;
        let end = self.list.viewport_bounds().bottom() + AHEAD;
        let below = (top..self.list.item_count()).take_while(|ix| self.list.bounds_for_item(*ix).is_some_and(|b| b.top() < end)).count();
        top.saturating_sub(KEPT)..top + below + KEPT
    }

    // ---------- links and moving about ----------

    fn follow(&mut self, url: &str, cx: &mut Context<Self>) {
        match target(&self.folder, url) {
            Target::Web if crate::control::testing() => self.opened.push(url.to_string()),
            Target::Web => cx.open_url(url),
            Target::Heading(name) => {
                if let Some(&item_ix) = self.document.headings.get(&name) {
                    self.list.scroll_to(ListOffset { item_ix, offset_in_item: px(0.) });
                    cx.notify();
                }
            }
            Target::File(path) if path.is_file() => cx.emit(RenderedEvent::OpenFile(path)),
            Target::File(path) => {
                let name = path.strip_prefix(&self.folder).unwrap_or(&path);
                cx.emit(RenderedEvent::Problem(format!("There is no file {}.", name.display())));
            }
            Target::Nothing => {}
        }
    }

    fn scroll(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let page = self.list.viewport_bounds().size.height * 0.9;
        match event.keystroke.key.as_str() {
            "up" => self.list.scroll_by(px(-40.)),
            "down" => self.list.scroll_by(px(40.)),
            "pageup" => self.list.scroll_by(-page),
            "pagedown" | "space" => self.list.scroll_by(page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        let text = TextSelection::selected_text(window, cx);
        if !text.trim().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.trim().to_string()));
        }
    }

    /// What a test checks: the text of the blocks near the screen, where the blocks are in the
    /// window, how much is kept, and what was opened.
    pub fn test_state(&self, cx: &App) -> serde_json::Value {
        let count = self.list.item_count();
        let text: Vec<_> = (0..count).filter_map(|ix| self.near.get(&ix)).map(|b| b.read(cx).rendered_text().as_str().to_string()).collect();
        let blocks: Vec<_> = (0..count)
            .filter_map(|ix| self.list.bounds_for_item(ix).map(|b| (ix, b)))
            .map(|(ix, b)| serde_json::json!({"ix": ix, "x": f32::from(b.origin.x), "y": f32::from(b.origin.y), "w": f32::from(b.size.width), "h": f32::from(b.size.height)}))
            .collect();
        serde_json::json!({
            "text": text.join("\n"), "failed": self.failed, "reading": self.reading.is_some() || self.stale, "blocks": blocks, "count": count,
            "near": self.near.len(), "top": self.list.logical_scroll_top().item_ix, "opened": self.opened,
            "pictures": self.pictures.values().filter(|(_, p)| matches!(p.get(), Some(Ok(_)))).count(),
        })
    }
}

impl Focusable for Rendered {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Rendered {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A click puts the keyboard in the block clicked, which goes when it is scrolled away: keep it here.
        if self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        self.keep(self.around(), Some(window), cx);
        self.let_go();
        self.catch_up(cx);
        let page = div()
            .size_full()
            .track_focus(&self.focus)
            // The component's name for text that can be copied: ⌘C is bound in it.
            .key_context("TextView")
            .on_action(cx.listener(Self::copy))
            .on_key_down(cx.listener(|this, event, _, cx| this.scroll(event, cx)))
            .text_color(c(theme::TEXT));
        if self.failed {
            let message = "Tern can't show this file formatted. Its source is fine to read and edit.";
            return page.flex().items_center().justify_center().p(px(24.)).text_color(c(theme::MUTED)).child(message);
        }
        let (this, list) = (cx.entity(), self.list.clone());
        page.relative().vertical_scrollbar(&self.list).child(container_query(move |size, _, _| {
            let side = ((size.width - px(COLUMN)) / 2.).max(px(MARGIN));
            gpui_kit::list(list, move |ix, _, cx| this.update(cx, |this, cx| this.block(ix, cx))).size_full().px(side)
        }))
    }
}

// ---------- reading a document ----------

#[derive(Default, Serialize, Deserialize)]
struct Document {
    blocks: Vec<Block>,
    /// Headings a link can lead to, by the name it uses, as places in `blocks`.
    headings: HashMap<String, usize>,
    /// The only pictures drawn, by the address the document gives them.
    pictures: HashMap<String, PathBuf>,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct Block {
    /// Its Markdown, with the link definitions it uses in front.
    source: String,
    /// The space between it and the block before it.
    above: f32,
}

/// The argument that makes this program read a document instead of opening windows.
pub const READ: &str = "--read-markdown";

/// `read`, in a process of its own. None for a document that can't be shown.
///
/// The component's parser panics on some documents (`a`, `===`, `---`, `b`, `===` on five lines, for
/// one). The component catches that, which does nothing in a release build: there a panic ends the
/// app, and every terminal with it. So a document, and each of its blocks, is parsed here first.
/// Parsing also leaves megabytes that macOS keeps for the process that freed them.
fn read_apart(text: &str, folder: &Path) -> Option<Document> {
    let mut reader = Command::new(std::env::current_exe().ok()?);
    let (_, document, _) = run_with_timeout(reader.arg(READ).arg(folder), text.as_bytes(), TOO_LONG).ok()?;
    // Should it end early, what it wrote is no document.
    serde_json::from_str(&document).ok()
}

/// What that process does: a text in, a `Document` out, or nothing.
pub fn read_here() {
    // Rather than abort, which macOS would report as a crash of Tern.
    std::panic::set_hook(Box::new(|_| std::process::exit(1)));
    let mut text = String::new();
    let folder = std::env::args_os().nth(2).unwrap_or_default();
    if std::io::stdin().read_to_string(&mut text).is_ok()
        && let Some(document) = read(&text, Path::new(&folder))
    {
        let _ = serde_json::to_writer(std::io::stdout().lock(), &document);
    }
}

/// What to draw for a file's text: its front matter as a block of code, and each picture that isn't
/// drawn as its description. None if it can't be drawn.
fn read(text: &str, folder: &Path) -> Option<Document> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let mut text = fence_front_matter(text);
    // As the component parses it.
    let mut options = ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    // A text with pictures replaced is another text to read, with none left to replace.
    for _ in 0..3 {
        let tree = to_mdast(&text, &options).ok()?;
        let Some((mut edits, pictures)) = find_pictures(&tree, &text, folder) else {
            // Dropping a tree this deep could use up the stack.
            std::mem::forget(tree);
            return None;
        };
        if edits.is_empty() {
            let (blocks, headings) = split(&tree, &text);
            // Each is parsed alone when it is drawn.
            for block in &blocks {
                to_mdast(&block.source, &options).ok()?;
            }
            return Some(Document { blocks, headings, pictures });
        }
        edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        for (range, new) in edits {
            text.replace_range(range, &new);
        }
    }
    None
}

/// Every node in a tree in the order of the text, with how deep it is and whether it is in a link.
fn nodes(tree: &Node) -> impl Iterator<Item = (&Node, usize, bool)> {
    let mut left = vec![(tree, 0, false)];
    std::iter::from_fn(move || {
        let (node, depth, linked) = left.pop()?;
        let in_link = linked || matches!(node, Node::Link(_) | Node::LinkReference(_));
        left.extend(node.children().into_iter().flatten().rev().map(|child| (child, depth + 1, in_link)));
        Some((node, depth, linked))
    })
}

fn range(node: &Node) -> Range<usize> {
    node.position().map(|p| p.start.offset..p.end.offset).unwrap_or_default()
}

/// What to put in place of the pictures that aren't drawn, and the files of those that are. None if
/// blocks are nested too deep to draw.
fn find_pictures(tree: &Node, text: &str, folder: &Path) -> Option<(Vec<Edit>, HashMap<String, PathBuf>)> {
    let mut found = Found { edits: vec![], pictures: HashMap::new() };
    let mut definitions = HashMap::new();
    let mut by_reference = vec![];
    for (node, depth, linked) in nodes(tree) {
        if depth > MAX_DEPTH {
            return None;
        }
        match node {
            Node::Image(image) => found.picture(range(node), &image.url, &image.alt, linked, folder),
            Node::ImageReference(image) => by_reference.push((range(node), image, linked)),
            Node::Definition(d) => {
                definitions.entry(d.identifier.as_str()).or_insert(d.url.as_str());
            }
            Node::Html(_) => found.html(range(node).start, text.get(range(node))?, folder)?,
            _ => {}
        }
    }
    for (range, image, linked) in by_reference {
        if let Some(url) = definitions.get(image.identifier.as_str()) {
            found.picture(range, url, &image.alt, linked, folder);
        }
    }
    Some((found.edits, found.pictures))
}

/// The document's top-level blocks, each to be read alone, and the places of its headings.
fn split(tree: &Node, text: &str) -> (Vec<Block>, HashMap<String, usize>) {
    let mut definitions = HashMap::new();
    for (node, ..) in nodes(tree) {
        if let Node::Definition(d) = node {
            definitions.entry(d.identifier.as_str()).or_insert(text.get(range(node)).unwrap_or_default());
        }
    }
    let parts = tree.children().into_iter().flatten().flat_map(|node| match node {
        Node::Definition(_) => &[],
        Node::List(list) if !list.ordered && range(node).len() > LONG_LIST => list.children.as_slice(),
        _ => std::slice::from_ref(node),
    });
    let (mut blocks, mut headings, mut same_name) = (vec![], HashMap::new(), HashMap::new());
    let mut last = None;
    for node in parts {
        if let Node::Heading(_) = node {
            let name = heading_name(&node.to_string());
            let before = same_name.entry(name.clone()).or_insert(0);
            // The second "Usage" is usage-1, as on GitHub.
            headings.insert(if *before == 0 { name } else { format!("{name}-{before}") }, blocks.len());
            *before += 1;
        }
        let mut source = String::new();
        let mut used: Vec<&str> = nodes(node)
            .filter_map(|(node, ..)| match node {
                Node::LinkReference(link) => Some(link.identifier.as_str()),
                Node::ImageReference(image) => Some(image.identifier.as_str()),
                _ => None,
            })
            .collect();
        used.sort();
        used.dedup();
        for definition in used.iter().filter_map(|id| definitions.get(id)) {
            source.extend([definition, "\n\n"]);
        }
        // From the start of its line: indented code is code by its indent.
        let Range { start, end } = range(node);
        let start = text[..start].rfind('\n').map_or(0, |newline| newline + 1);
        if end - start > MAX_BLOCK {
            source = "*This part is too long to show formatted. The source has all of it.*".into();
        } else {
            source.push_str(&text[start..end]);
        }
        blocks.push(Block { source, above: last.map_or(ENDS, |last| space_between(last, node)) });
        last = Some(node);
    }
    (blocks, headings)
}

fn space_between(above: &Node, below: &Node) -> f32 {
    match (above, below) {
        (Node::ListItem(_), Node::ListItem(_)) => 3.,
        (Node::Heading(_), _) => 8.,
        (_, Node::Heading(h)) if h.depth < 3 => 28.,
        (_, Node::Heading(_)) | (Node::ThematicBreak(_), _) | (_, Node::ThematicBreak(_)) => 20.,
        _ => 12.,
    }
}

type Edit = (Range<usize>, String);

struct Found {
    edits: Vec<Edit>,
    pictures: HashMap<String, PathBuf>,
}

impl Found {
    /// Draw a picture, or put its description in its place: a link to it, unless it is in one.
    fn picture(&mut self, range: Range<usize>, url: &str, alt: &str, linked: bool, folder: &Path) {
        if let Some(path) = drawable(folder, url) {
            self.pictures.insert(url.to_string(), path);
            return;
        }
        let text = format!("<em>{}</em>", literal(description(alt, url)));
        let link = !linked && !matches!(target(folder, url), Target::Nothing);
        self.edits.push((range, if link { format!("[{text}](<{}>)", literal(url)) } else { text }));
    }

    /// The same for raw HTML, which starts at `at`. None if its tags nest too deep.
    fn html(&mut self, at: usize, html: &str, folder: &Path) -> Option<()> {
        let mut open = 0usize;
        let mut from = 0;
        while let Some(start) = html[from..].find('<').map(|i| from + i) {
            from = start + 1;
            let closing = html[from..].starts_with('/');
            let rest = &html[from + closing as usize..];
            let name = rest.find(|c: char| !c.is_ascii_alphanumeric()).map_or(rest, |end| &rest[..end]).to_ascii_lowercase();
            match name.as_str() {
                "img" if !closing => {
                    let Some((len, url, alt)) = img_tag(&rest[name.len()..]) else { continue };
                    let end = from + name.len() + len;
                    match drawable(folder, url) {
                        Some(path) => {
                            self.pictures.insert(url.to_string(), path);
                        }
                        // The description is written as HTML already: its own `&` stand.
                        None => self.edits.push((at + start..at + end, format!("<em>{}</em>", literal(description(alt, url)).replace("&#38;", "&")))),
                    }
                    from = end;
                }
                // Comments, and tags that hold nothing or are closed by the next of their kind.
                "" | "br" | "hr" | "source" | "input" | "wbr" | "meta" | "link" | "p" | "li" | "td" | "th" | "tr" => {}
                _ if closing => open = open.saturating_sub(1),
                _ => open += 1,
            }
            if open > MAX_DEPTH {
                return None;
            }
        }
        Some(())
    }
}

/// An `<img` tag's length from after its name, its address and its description.
fn img_tag(tag: &str) -> Option<(usize, &str, &str)> {
    let (mut url, mut alt) = ("", "");
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some((tag.len() - after.len(), url, alt));
        }
        let (name, after) = rest.split_at(rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))?);
        rest = after.trim_start();
        let Some(value) = rest.strip_prefix('=').map(str::trim_start) else { continue };
        let quoted = value.strip_prefix('"').map(|v| (v, '"')).or_else(|| value.strip_prefix('\'').map(|v| (v, '\'')));
        let value = match quoted {
            Some((value, quote)) => {
                let (value, after) = value.split_once(quote)?;
                rest = after;
                value
            }
            None => {
                let (value, after) = value.split_at(value.find(|c: char| c.is_ascii_whitespace() || c == '>')?);
                rest = after;
                value
            }
        };
        if name.eq_ignore_ascii_case("src") {
            url = value;
        } else if name.eq_ignore_ascii_case("alt") {
            alt = value;
        }
    }
}

fn description<'a>(alt: &'a str, url: &'a str) -> &'a str {
    match (alt.trim(), url) {
        ("", url) if url.starts_with("data:") => "picture",
        ("", url) => url,
        (alt, _) => alt,
    }
}

/// Text that stays as it is in Markdown and in HTML: no character of it means anything.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            ch if ch.is_ascii_punctuation() && ch != ';' => out.push_str(&format!("&#{};", ch as u32)),
            ch if ch.is_whitespace() => out.push(' '),
            ch => out.push(ch),
        }
    }
    out
}

/// Front matter (a few lines of YAML between `---` at the start of a file) as a block of code.
/// Markdown has no such thing and would make a heading of it.
fn fence_front_matter(text: &str) -> String {
    let body = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"));
    let parts = body.and_then(|body| {
        let end =
            body.split_inclusive('\n').scan(0, |at, line| Some((std::mem::replace(at, *at + line.len()), line))).find(|(_, line)| line.trim_end() == "---")?;
        Some((&body[..end.0], &body[end.0 + end.1.len()..]))
    });
    match parts {
        // A `---` that only draws a line has no `name: value` right under it.
        Some((yaml, rest)) if yaml.lines().next().is_some_and(|line| line.contains(':')) && !yaml.contains("~~~") => format!("~~~yaml\n{yaml}~~~\n{rest}"),
        _ => text.to_string(),
    }
}

/// The name a link to a heading uses, as GitHub makes it: "What's new?" is `whats-new`.
fn heading_name(text: &str) -> String {
    let kept = text.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    kept.flat_map(char::to_lowercase).map(|c| if c == ' ' { '-' } else { c }).collect()
}

// ---------- addresses ----------

#[derive(Debug, PartialEq)]
enum Target {
    /// A web page or a mail address: the browser's.
    Web,
    Heading(String),
    /// A file, which may not be there.
    File(PathBuf),
    Nothing,
}

/// Where a link in a document in `folder` leads. Only the web, mail and files by their path lead
/// anywhere: `javascript:`, `data:`, `file:` and whatever an app registered do not.
fn target(folder: &Path, url: &str) -> Target {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme).filter(|s| !s.contains(['/', '#', '?']));
    if let Some(scheme) = scheme {
        return if ["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) { Target::Web } else { Target::Nothing };
    }
    let (path, heading) = url.split_once('#').unwrap_or((url, ""));
    let path = path.split('?').next().unwrap_or_default();
    match path {
        "" if heading.is_empty() => Target::Nothing,
        "" => Target::Heading(percent_decode(heading).to_lowercase()),
        _ if path.starts_with("//") => Target::Nothing,
        _ => Target::File(folder.join(percent_decode(path))),
    }
}

fn percent_decode(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |b: &u8| (*b as char).to_digit(16);
        match (first, tail) {
            (b'%', [a, b, after @ ..]) if hex(a).is_some() && hex(b).is_some() => {
                out.push((hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0)) as u8);
                rest = after;
            }
            _ => {
                out.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file of a picture drawn in the document: one on this Mac, and not an animation, which would
/// be redrawn all the time and keep every frame in memory.
fn drawable(folder: &Path, url: &str) -> Option<PathBuf> {
    let Target::File(path) = target(folder, url) else { return None };
    (crate::editor::is_image(&path) && path.is_file() && !is_animation(&path)).then_some(path)
}

fn is_animation(path: &Path) -> bool {
    let mut head = [0; 21];
    let read = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    // A GIF, or a WebP whose header has the animation flag.
    head.starts_with(b"GIF8") || (read == head.len() && head.starts_with(b"RIFF") && &head[8..16] == b"WEBPVP8X" && head[20] & 2 != 0)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in GPUI's `test` macro in place of the standard one.
    use super::{Target, fence_front_matter, heading_name, is_animation, is_markdown, percent_decode, read, target};
    use std::path::{Path, PathBuf};

    /// The Markdown drawn for each block of `text`.
    fn drawn(text: &str) -> Vec<String> {
        read(text, Path::new("/nowhere")).unwrap_or_default().blocks.into_iter().map(|b| b.source).collect()
    }

    #[test]
    fn markdown_files_by_extension() {
        assert!(["a.md", "README.MD", "b.markdown", "c.mdx"].iter().all(|f| is_markdown(Path::new(f))));
        assert!(["a.rs", "md", "a.md.txt", "Untitled-1"].iter().all(|f| !is_markdown(Path::new(f))));
    }

    #[test]
    fn links_lead_to_the_web_a_heading_a_file_or_nowhere() {
        let to = |url: &str| target(Path::new("/docs"), url);
        assert!(["https://a.b/c", "HTTP://a.b", "mailto:a@b.c"].iter().all(|u| to(u) == Target::Web));
        let nowhere = [
            "javascript:alert(1)",
            "JavaScript:x",
            "data:text/html,x",
            "file:///Applications/Calculator.app",
            "vscode://x",
            "x-apple:y",
            "//host/share",
            "",
            "#",
        ];
        for url in nowhere {
            assert_eq!(to(url), Target::Nothing, "{url}");
        }
        assert_eq!(to("#What-s-new"), Target::Heading("what-s-new".into()));
        assert_eq!(to("guide%20one.md#top"), Target::File(PathBuf::from("/docs/guide one.md")));
        assert_eq!(to("../a.md?raw=1"), Target::File(PathBuf::from("/docs/../a.md")));
        assert_eq!(to("./a:b.md"), Target::File(PathBuf::from("/docs/./a:b.md")), "a colon after a slash is part of a name");
        assert_eq!(percent_decode("100%25%zz%"), "100%%zz%");
    }

    #[test]
    fn pictures_not_drawn_become_their_description() {
        assert_eq!(drawn("![A *b*](http://x/y.png)"), ["[<em>A b</em>](<http&#58;&#47;&#47;x&#47;y&#46;png>)"]);
        assert_eq!(drawn("[![CI](http://x/b.svg)](http://x)"), ["[<em>CI</em>](http://x)"], "in a link, the link stays the link");
        assert_eq!(drawn("![Web][w]\n\n[w]: http://x/y.png"), ["[<em>Web</em>](<http&#58;&#47;&#47;x&#47;y&#46;png>)"]);
        assert_eq!(drawn("![x](javascript:y)"), ["<em>x</em>"]);
        assert_eq!(drawn("<p><IMG width=3 alt='A &amp; b' src=\"//x/y.png\"/></p>"), ["<p><em>A &amp; b</em></p>"]);
        assert_eq!(drawn("`![a](http://x)` <img"), ["`![a](http://x)` <img"], "code and unfinished tags stay");
        assert_eq!(drawn("> a\n> ![](http://x/é.png)"), ["> a\n> [<em>http&#58;&#47;&#47;x&#47;é&#46;png</em>](<http&#58;&#47;&#47;x&#47;é&#46;png>)"]);
    }

    #[test]
    fn draws_pictures_that_are_files_here() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/markdown");
        let doc = read("![a](pictures/blocks.png) <img src='pictures/blocks.png'> ![b](pictures/none.png)", &fixture).unwrap_or_default();
        assert_eq!(doc.pictures.get("pictures/blocks.png"), Some(&fixture.join("pictures/blocks.png")));
        assert!(doc.pictures.len() == 1 && doc.blocks.iter().any(|b| b.source.contains("<em>b</em>")));
    }

    #[test]
    fn animations_are_not_drawn() {
        let dir = std::env::temp_dir().join(format!("tern-markdown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let animated = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            is_animation(&dir.join(name))
        };
        assert!(animated("a.gif", b"GIF89a"));
        assert!(animated("b.webp", b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02"));
        assert!(!animated("c.webp", b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x10"));
        assert!(!animated("d.png", b"\x89PNG"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn headings_by_the_names_links_use() {
        assert_eq!(heading_name("What's new in 2.0?"), "whats-new-in-20");
        assert_eq!(heading_name("Über `code_x` & more"), "über-code_x--more");
        let doc = read("# Use\n\ntext\n\n## Use\n\nSet\n===\n", Path::new("/")).unwrap_or_default();
        let mut names: Vec<_> = doc.headings.into_iter().collect();
        names.sort();
        assert_eq!(names, [("set".into(), 3), ("use".into(), 0), ("use-1".into(), 2)]);
    }

    #[test]
    fn blocks_are_read_alone_with_the_definitions_they_use() {
        let text = "# A\n\n[x][One] and [two]\n\n[one]: /1\n[two]: /2 't'\n[three]: /3\n\n    code\n\n- a\n- b\n";
        assert_eq!(drawn(text), ["# A", "[one]: /1\n\n[two]: /2 't'\n\n[x][One] and [two]", "    code", "- a\n- b"]);
        let space: Vec<f32> = read("a\n\nb\n\n# c\n\nd\n\n---\n", Path::new("/")).unwrap_or_default().blocks.iter().map(|b| b.above).collect();
        assert_eq!(space, [super::ENDS, 12., 28., 8., 20.]);
        assert!(drawn(&"long ".repeat(20_000))[0].contains("too long"));
        let list = "- an item\n  - one in it\n".repeat(300);
        let items = drawn(&list);
        assert!(items.len() == 300 && items[299] == "- an item\n  - one in it", "a long list, item by item");
    }

    #[test]
    fn front_matter_is_drawn_as_code() {
        assert_eq!(fence_front_matter("---\nname: x\n---\n# A\n"), "~~~yaml\nname: x\n~~~\n# A\n");
        assert_eq!(fence_front_matter("---\r\nname: x\r\n---\r\n"), "~~~yaml\nname: x\r\n~~~\n");
        for plain in ["---\n\ntext: a\n\n---\n", "---\nname: x\n", "# A\n---\nb: c\n---\n", "---\n---\n"] {
            assert_eq!(fence_front_matter(plain), plain);
        }
    }

    #[test]
    fn nesting_too_deep_to_draw_is_refused() {
        // The other reason to refuse a document, a panic in the parser, is in tests/markdown.mjs.
        let shown = |text: &str| read(text, Path::new("/")).is_some();
        assert!(shown("> > > - a\n>       - b\n\n<div><p>c<p>d<p>e<br><br></div>"));
        assert!(!shown(&format!("{}x", ">".repeat(3000))));
        assert!(!shown(&"<div>".repeat(3000)) && !shown(&"<div></p>".repeat(3000)));
        assert!(shown(&"<div></div><li><br>".repeat(3000)), "side by side is not deep");
    }
}
