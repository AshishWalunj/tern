//! The Settings page's Input bindings: every command in one list, with the keys and mouse buttons it has, and the
//! card that asks for a new one. Nothing is kept here: the list is read from settings.json's `bindings` and the
//! defaults (src/bindings.rs), and each change is written there at once.

use gpui_kit::component::input::{Input as TextInput, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::bindings::{self, Binding, Bindings, Category, Chosen, Command, Input, Scope};
use crate::settings::{self, Settings};
use crate::settings_page::{Segment, group, segmented};
use crate::theme::{self, c};
use crate::ui;

/// What the card asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Keyboard,
    Mouse,
    Both,
}

impl Kind {
    fn of(input: &Input) -> Kind {
        match input {
            Input::Key { .. } => Kind::Keyboard,
            Input::Mouse { mods, .. } if mods.modified() => Kind::Both,
            Input::Mouse { .. } => Kind::Mouse,
        }
    }

    fn scopes(self) -> &'static [Scope] {
        if self == Kind::Keyboard { &Scope::KEYS } else { &Scope::ALL }
    }
}

/// A binding being chosen, in the card over the page.
struct Choice {
    /// The command's id.
    command: String,
    /// The binding it replaces; None when it is added to what the command has.
    was: Option<Binding>,
    kind: Kind,
    input: Option<Input>,
    scope: Scope,
    /// Takes every key press while the card is up, so none runs what it is bound to now.
    _keys: Subscription,
}

impl Choice {
    fn binding(&self) -> Option<Binding> {
        Some(Binding { input: self.input.clone()?, scope: self.scope })
    }
}

/// What the card says about the binding chosen.
#[derive(Default)]
struct Review {
    /// Why it can't be saved.
    refusal: Option<String>,
    /// The command that has it in the same place, which saving takes it from.
    taken_from: Option<String>,
    notes: Vec<String>,
}

pub struct BindingsPage {
    query: Entity<InputState>,
    /// The one category listed; None for all.
    category: Option<Category>,
    choice: Option<Choice>,
    focus: FocusHandle,
    _query: Subscription,
}

impl BindingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find an action, or a shortcut such as ⌘P"));
        let changed = cx.subscribe(&query, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        BindingsPage { query, category: None, choice: None, focus: cx.focus_handle(), _query: changed }
    }

    /// Whether the card is up, waiting for a key or a mouse button.
    pub fn is_choosing(&self) -> bool {
        self.choice.is_some()
    }

    fn chosen(cx: &App) -> &Chosen {
        &cx.global::<Settings>().file.bindings
    }

    /// Change the bindings in settings.json.
    fn edit(cx: &mut App, change: impl FnOnce(&[Command], &mut Chosen)) {
        let mut chosen = Self::chosen(cx).clone();
        change(&cx.global::<Bindings>().commands, &mut chosen);
        settings::update(cx, |f| f.bindings = chosen);
    }

    // ---------- the card ----------

    /// Ask for a binding for a command: in place of `was`, or one more.
    fn choose(&mut self, command: &str, was: Option<Binding>, window: &mut Window, cx: &mut Context<Self>) {
        // A command that acts on a terminal is offered a binding there first, as its default is.
        let usual = cx.global::<Bindings>().commands.iter().find(|c| c.id == command).and_then(|c| c.defaults.first()).map(|b| b.scope);
        let (me, page) = (cx.weak_entity(), window.window_handle());
        let keys = cx.intercept_keystrokes(move |e, window, cx| {
            if window.window_handle() == page {
                cx.stop_propagation();
                let _ = me.update(cx, |this, cx| this.key(&e.keystroke, cx));
            }
        });
        self.choice = Some(Choice {
            command: command.to_string(),
            kind: was.as_ref().map_or(Kind::Keyboard, |b| Kind::of(&b.input)),
            input: was.as_ref().map(|b| b.input.clone()),
            scope: was.as_ref().map(|b| b.scope).or(usual).unwrap_or(Scope::Anywhere),
            was,
            _keys: keys,
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.choice = None;
        cx.notify();
    }

    /// A key pressed with the card up. Esc and Enter on their own can't be bound, so they answer the card.
    fn key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(choice) = &mut self.choice else { return };
        match k.key.as_str() {
            "escape" if !k.modifiers.modified() => self.cancel(cx),
            "enter" if !k.modifiers.modified() => self.save(cx),
            key if choice.kind == Kind::Keyboard && bindings::is_key(key) => {
                choice.input = Some(Input::Key { mods: k.modifiers, key: key.to_string() });
                cx.notify();
            }
            _ => {}
        }
    }

    /// A mouse button pressed in the card's box. Which of the two mouse kinds it is follows the keys held, so a
    /// press is never lost to the wrong one being selected.
    fn button(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if let Some(choice) = &mut self.choice {
            let input = Input::Mouse { mods: e.modifiers, button: e.button };
            choice.kind = Kind::of(&input);
            choice.input = Some(input);
            cx.notify();
        }
    }

    fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if let Some(choice) = &mut self.choice {
            choice.kind = kind;
            choice.input = choice.input.take().filter(|i| Kind::of(i) == kind);
            if !kind.scopes().contains(&choice.scope) {
                choice.scope = Scope::Anywhere;
            }
            cx.notify();
        }
    }

    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if let Some(choice) = &mut self.choice {
            choice.scope = scope;
            cx.notify();
        }
    }

    fn review(choice: &Choice, cx: &App) -> Review {
        let Some(binding) = choice.binding() else { return Review::default() };
        if let Some(why) = binding.input.refusal() {
            return Review { refusal: Some(why.into()), ..Default::default() };
        }
        let keys = binding.input.label();
        let mut review = Review::default();
        for (other, theirs) in bindings::clashes(&cx.global::<Bindings>().commands, Self::chosen(cx), &choice.command, &binding) {
            if theirs.scope == binding.scope {
                review.taken_from = Some(other.label.clone());
            } else if theirs.scope == Scope::Anywhere {
                review.notes.push(format!("{}: {keys} does this instead of \"{}\".", binding.scope.title(), other.label));
            } else {
                review.notes.push(format!("{}: {keys} stays \"{}\".", theirs.scope.title(), other.label));
            }
        }
        review.notes.extend(bindings::warnings(&binding, cx));
        review
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(choice) = &self.choice else { return };
        let Some(binding) = choice.binding().filter(|b| b.input.refusal().is_none()) else { return };
        let (command, was) = (choice.command.clone(), choice.was.clone());
        self.choice = None;
        Self::edit(cx, |all, chosen| bindings::bind(all, chosen, &command, was.as_ref(), binding));
        cx.notify();
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(Choice { command, was: Some(was), .. }) = self.choice.take() {
            Self::edit(cx, |all, chosen| bindings::unbind(all, chosen, &command, &was));
        }
        cx.notify();
    }

    fn reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Reset every input binding?",
            Some("All actions go back to the keys Tern came with."),
            &["Reset all", "Cancel"],
            cx,
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| Self::edit(cx, |_, chosen| chosen.clear()));
            }
        })
        .detach();
    }

    /// The card that asks for a binding, over the whole page.
    pub fn card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let choice = self.choice.as_ref()?;
        let command = cx.global::<Bindings>().commands.iter().find(|c| c.id == choice.command)?;
        let review = Self::review(choice, cx);
        let (label, defaults) = (command.label.trim_end_matches('…').to_string(), in_words(&command.defaults));
        let (kind, scope) = (choice.kind, choice.scope);
        let can_save = choice.input.is_some() && review.refusal.is_none();
        let me = cx.weak_entity();
        let kinds =
            [("binding-keyboard", "Keyboard", Kind::Keyboard), ("binding-mouse", "Mouse", Kind::Mouse), ("binding-both", "Keyboard + mouse", Kind::Both)];
        let kinds = kinds.map(|(id, title, k)| -> Segment { (id, title, kind == k, on_page(&me, move |this, cx| this.set_kind(k, cx))) });
        let scopes =
            kind.scopes().iter().map(|&s| -> Segment { (s.title(), s.title(), scope == s, on_page(&me, move |this, cx| this.set_scope(s, cx))) }).collect();
        let ask = match kind {
            Kind::Keyboard => "Press the keys",
            Kind::Mouse => "Press a mouse button here",
            Kind::Both => "Hold ⌘, ⌃, ⌥ or ⇧ and press a mouse button here",
        };
        // GPUI passes on five buttons, whatever the mouse has.
        let limits: &[&'static str] = match kind {
            Kind::Keyboard => &[],
            _ => &["Left, right, middle or a side button (Mouse 4 or 5).", "Other buttons don't reach Tern: set them to send a key instead."],
        };
        let limits = limits.iter().map(|text| div().text_size(px(11.5)).text_color(c(theme::FAINT)).child(*text));
        let pad = div()
            .id("binding-pad")
            .h(px(96.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .border_1()
            .border_dashed()
            .border_color(c(theme::LINE_STRONG))
            .bg(c(theme::BG))
            .capture_any_mouse_down(cx.listener(|this, e, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                if this.choice.as_ref().is_some_and(|c| c.kind != Kind::Keyboard) {
                    this.button(e, cx);
                }
            }))
            .child(match &choice.input {
                Some(input) => div().text_size(px(24.)).text_color(c(theme::TEXT_STRONG)).child(input.label()),
                None => div().flex().flex_col().items_center().gap(px(3.)).text_size(px(13.)).text_color(c(theme::MUTED)).child(ask).children(limits),
            });
        let line = |color: theme::Token, text: String| div().text_size(px(12.5)).text_color(c(color)).child(text);
        let messages = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            // Room for a line, so the buttons stay put as messages come and go.
            .min_h(px(18.))
            .children(review.refusal.map(|why| line(theme::RED, why)))
            .children(review.taken_from.as_ref().map(|other| line(theme::AMBER, format!("This is \"{other}\" now. Replace takes it from there."))))
            .children(review.notes.into_iter().map(|note| line(theme::MUTED, note)));
        let save = div()
            .id("binding-save")
            .px(px(12.))
            .py(px(6.))
            .rounded(px(7.))
            .border_1()
            .border_color(c(theme::AMBER))
            .bg(c(theme::AMBER))
            .text_color(c(theme::ON_AMBER))
            .font_weight(FontWeight::MEDIUM)
            .when(!can_save, |d| d.opacity(0.4))
            .when(can_save, |d| d.hover(|s| s.bg(c(theme::AMBER_HOVER))).on_click(cx.listener(|this, _, _, cx| this.save(cx))))
            .child(if review.taken_from.is_some() { "Replace" } else { "Save" });
        let card = div()
            .id("binding-card")
            .w(px(580.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(20.))
            .rounded(px(12.))
            .border_1()
            .border_color(c(theme::LINE_STRONG))
            .bg(c(theme::RAISED))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(c(theme::TEXT_STRONG)).child(label))
                    .child(div().text_size(px(12.)).text_color(c(theme::MUTED)).child(format!("Default: {defaults}"))),
            )
            .child(div().flex().child(segmented(kinds.into())))
            .child(pad)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(12.)).text_color(c(theme::MUTED)).child(if kind == Kind::Keyboard { "Works in" } else { "Works over" }))
                    .child(div().flex().child(segmented(scopes))),
            )
            .child(messages)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(choice.was.is_some().then(|| ui::text_button("binding-remove", "Remove").on_click(cx.listener(|this, _, _, cx| this.remove(cx)))))
                    .child(div().flex_1())
                    .child(ui::text_button("binding-cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
                    .child(save),
            );
        Some(
            div()
                .id("binding-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(110.))
                .bg(hsla(0., 0., 0., 0.35))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.cancel(cx)))
                .child(card)
                .into_any_element(),
        )
    }

    // ---------- the list ----------

    /// The commands listed for what is typed and the category picked, by category.
    fn listed<'a>(&self, cx: &'a App) -> Vec<(Category, Vec<&'a Command>)> {
        let query = self.query.read(cx).value().trim().to_lowercase();
        let chosen = Self::chosen(cx);
        let matches = |command: &Command| {
            let words = [command.label.as_str(), command.category.title()].into_iter().chain(command.keywords.iter().copied());
            query.is_empty()
                || words.into_iter().any(|w| w.to_lowercase().contains(&query))
                || bindings::of(command, chosen)
                    .iter()
                    .any(|b| b.input.label().to_lowercase().contains(&query) || b.to_string().to_lowercase().contains(&query))
        };
        let categories = Category::ALL.into_iter().filter(|c| self.category.is_none_or(|only| only == *c));
        categories
            .map(|category| (category, cx.global::<Bindings>().commands.iter().filter(|c| c.category == category && matches(c)).collect::<Vec<_>>()))
            .filter(|(_, commands)| !commands.is_empty())
            .collect()
    }

    fn row(&self, command: &Command, cx: &Context<Self>) -> AnyElement {
        let id = &command.id;
        let chosen = Self::chosen(cx);
        let list = bindings::of(command, chosen);
        let changed = chosen.contains_key(id);
        let chip = |n: usize, b: &Binding| {
            let (command, was) = (id.clone(), b.clone());
            div()
                .id(SharedString::from(format!("binding-{id}-{n}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(c(theme::LINE))
                .bg(c(theme::BG))
                .text_size(px(12.5))
                .text_color(c(theme::TEXT))
                .hover(|s| s.border_color(c(theme::BORDER_HOVER)))
                .tooltip(ui::tooltip("Change or remove"))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(&command, Some(was.clone()), window, cx)))
                .child(b.input.label())
                .when(b.scope != Scope::Anywhere, |d| d.child(div().text_size(px(11.)).text_color(c(theme::FAINT)).child(b.scope.title())))
        };
        let reset = changed.then(|| {
            let mut tip = format!("Back to the default: {}", in_words(&command.defaults));
            let commands = &cx.global::<Bindings>().commands;
            let holders = command.defaults.iter().flat_map(|d| bindings::clashes(commands, chosen, id, d).into_iter().filter(|(_, b)| b.scope == d.scope));
            for (other, _) in holders {
                tip.push_str(&format!(", taken from \"{}\"", other.label));
            }
            let command = id.clone();
            ui::icon_button(SharedString::from(format!("binding-reset-{id}")), "icons/rotate-ccw.svg", tip)
                .on_click(move |_, _, cx| Self::edit(cx, |all, chosen| bindings::reset(all, chosen, &command)))
        });
        let (add, unset) = (id.clone(), id.clone());
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(40.))
            .pl(px(16.))
            .pr(px(8.))
            .py(px(5.))
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(c(theme::TEXT)).child(command.label.clone()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(5.))
                    .children(list.iter().enumerate().map(|(n, b)| chip(n, b)))
                    .when(list.is_empty(), |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("binding-{id}-none")))
                                .px(px(8.))
                                .text_size(px(12.5))
                                .text_color(c(theme::FAINT))
                                .hover(|s| s.text_color(c(theme::TEXT)))
                                .on_click(cx.listener(move |this, _, window, cx| this.choose(&unset, None, window, cx)))
                                .child("Not assigned"),
                        )
                    })
                    .children(reset)
                    .child(
                        ui::icon_button(SharedString::from(format!("binding-add-{id}")), "icons/plus.svg", "Add a binding")
                            .on_click(cx.listener(move |this, _, window, cx| this.choose(&add, None, window, cx))),
                    ),
            )
            .into_any_element()
    }

    // ---------- tests ----------

    /// What is listed and what the card shows.
    pub fn test_state(&self, cx: &App) -> serde_json::Value {
        let rows: Vec<_> = self
            .listed(cx)
            .into_iter()
            .flat_map(|(category, commands)| commands.into_iter().map(move |c| (category, c)))
            .map(|(category, c)| serde_json::json!({ "id": c.id, "label": c.label, "category": category.title(), "bindings": bindings::of(c, Self::chosen(cx)).iter().map(Binding::to_string).collect::<Vec<_>>(), "menuKeys": menu_keys(c, cx) }))
            .collect();
        let card = self.choice.as_ref().map(|choice| {
            let review = Self::review(choice, cx);
            serde_json::json!({
                "command": choice.command, "kind": format!("{:?}", choice.kind), "input": choice.input.as_ref().map(Input::label), "scope": choice.scope.title(),
                "refusal": review.refusal, "takenFrom": review.taken_from, "notes": review.notes,
            })
        });
        serde_json::json!({ "rows": rows, "card": card })
    }

    /// "search" (text), "category" (its title, or null), "edit" (a command's id; with `index`, that binding of it), "kind"
    /// ("keyboard"/"mouse"/"both"), "scope" (its title), "save", "remove", "reset" (an id), "reset_all".
    pub fn test_op(&mut self, op: &str, arg: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let text = arg.as_str().unwrap_or("");
        match op {
            "search" => self.query.update(cx, |q, cx| q.set_value(text.to_string(), window, cx)),
            "category" => self.category = Category::ALL.into_iter().find(|c| c.title() == text),
            "edit" => {
                let id = arg["id"].as_str().unwrap_or(text).to_string();
                let commands = &cx.global::<Bindings>().commands;
                let list = commands.iter().find(|c| c.id == id).map(|c| bindings::of(c, Self::chosen(cx))).unwrap_or_default();
                let was = arg["index"].as_u64().and_then(|i| list.get(i as usize).cloned());
                self.choose(&id, was, window, cx);
            }
            "kind" => self.set_kind(
                if text == "mouse" {
                    Kind::Mouse
                } else if text == "both" {
                    Kind::Both
                } else {
                    Kind::Keyboard
                },
                cx,
            ),
            "scope" => Scope::ALL.into_iter().filter(|s| s.title() == text).for_each(|s| self.set_scope(s, cx)),
            "save" => self.save(cx),
            "remove" => self.remove(cx),
            "reset" => Self::edit(cx, |all, chosen| bindings::reset(all, chosen, text)),
            "reset_all" => self.reset_all(window, cx),
            _ => {}
        }
        cx.notify();
    }
}

/// The keys the keymap has for a command's own action, where the menu bar looks for them (for tests).
fn menu_keys(command: &Command, cx: &App) -> Vec<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap.bindings_for_action(command.action.as_ref()).flat_map(|k| k.keystrokes().iter().map(|k| k.key().to_string())).collect()
}

/// "⌘P", "⌘= or ⌘+", "⌘K in Terminal", "none".
fn in_words(list: &[Binding]) -> String {
    let words: Vec<String> =
        list.iter().map(|b| if b.scope == Scope::Anywhere { b.input.label() } else { format!("{} in {}", b.input.label(), b.scope.title()) }).collect();
    if words.is_empty() { "none".into() } else { words.join(" or ") }
}

/// A segment's click that runs `f` on the page.
fn on_page(me: &WeakEntity<BindingsPage>, f: impl Fn(&mut BindingsPage, &mut Context<BindingsPage>) + 'static) -> Box<dyn Fn(&mut App)> {
    let me = me.clone();
    Box::new(move |cx| {
        let _ = me.update(cx, |this, cx| f(this, cx));
    })
}

impl Render for BindingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.weak_entity();
        let only = |category: Option<Category>| {
            on_page(&me, move |this, cx| {
                this.category = category;
                cx.notify();
            })
        };
        let mut categories: Vec<Segment> = vec![("bindings-all", "All", self.category.is_none(), only(None))];
        categories.extend(Category::ALL.map(|c| -> Segment { (c.title(), c.title(), self.category == Some(c), only(Some(c))) }));
        let groups: Vec<AnyElement> =
            self.listed(cx).into_iter().map(|(category, commands)| group(category.title(), commands.into_iter().map(|c| self.row(c, cx)).collect())).collect();
        let nothing = groups.is_empty();
        let any_changed = !Self::chosen(cx).is_empty();
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(div().flex().flex_col().gap(px(10.)).child(TextInput::new(&self.query).prefix(Icon::default().path("icons/search.svg").small())).child(
                div().flex().items_center().child(segmented(categories)).child(div().flex_1()).when(any_changed, |d| {
                    d.child(ui::small_button("bindings-reset-all", "Reset all…").on_click(cx.listener(|this, _, window, cx| this.reset_all(window, cx))))
                }),
            ))
            .children(groups)
            .when(nothing, |d| d.child(div().text_color(c(theme::MUTED)).child("No action matches.")))
    }
}
