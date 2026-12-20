//! What a source file declares and what it brings in from other files, read from its syntax tree. The parser
//! and the grammars are the ones the editor colours code with, so this adds none to Tern.
//!
//! Trees are walked with a cursor, never by a function calling itself: generated code nests deeper than a
//! thread's stack, and a release build ends on a stack overflow.

use std::ops::{ControlFlow, Range};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::highlighter::LanguageRegistry;
use tree_sitter::{Language, Node, ParseOptions, ParseState, Parser, Tree};

/// The languages definitions are looked up in: the ones with a grammar built in that have functions and imports.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    JavaScript,
    TypeScript,
    Tsx,
    Rust,
    Python,
    Go,
}

impl Lang {
    pub fn of(path: &Path) -> Option<Lang> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "js" | "mjs" | "cjs" | "jsx" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "rs" => Lang::Rust,
            "py" | "pyi" => Lang::Python,
            "go" => Lang::Go,
            _ => return None,
        })
    }

    fn grammar(self) -> Option<Language> {
        static LOADED: [OnceLock<Option<Language>>; 6] = [const { OnceLock::new() }; 6];
        let name = match self {
            Lang::JavaScript => "javascript",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::Rust => "rust",
            Lang::Python => "python",
            Lang::Go => "go",
        };
        LOADED[self as usize].get_or_init(|| LanguageRegistry::singleton().language(name).and_then(|config| config.language)).clone()
    }

    /// JavaScript and TypeScript files bring each other in.
    pub fn is_script(self) -> bool {
        matches!(self, Lang::JavaScript | Lang::TypeScript | Lang::Tsx)
    }

    /// Whether a file of `other` can hold what a file of this language names.
    pub fn shares(self, other: Lang) -> bool {
        self == other || (self.is_script() && other.is_script())
    }

    /// The node kinds that bound where a name can be used.
    fn scopes(self) -> &'static [&'static str] {
        match self {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => &[
                "statement_block",
                "function_declaration",
                "function_expression",
                "generator_function",
                "generator_function_declaration",
                "arrow_function",
                "method_definition",
                "for_statement",
                "for_in_statement",
                "catch_clause",
                "class_static_block",
                "class_declaration",
                "abstract_class_declaration",
                "class",
                "interface_declaration",
                "type_alias_declaration",
                "function_signature",
                "method_signature",
                "function_type",
            ],
            Lang::Rust => &[
                "block",
                "function_item",
                "function_signature_item",
                "closure_expression",
                "match_arm",
                "for_expression",
                "if_expression",
                "while_expression",
                "impl_item",
                "trait_item",
                "struct_item",
                "enum_item",
            ],
            Lang::Python => &[
                "function_definition",
                "lambda",
                "class_definition",
                "list_comprehension",
                "set_comprehension",
                "dictionary_comprehension",
                "generator_expression",
            ],
            Lang::Go => &[
                "block",
                "function_declaration",
                "method_declaration",
                "func_literal",
                "if_statement",
                "for_statement",
                "expression_switch_statement",
                "type_switch_statement",
                "select_statement",
                "expression_case",
                "type_case",
                "default_case",
                "communication_case",
                "type_spec",
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Function,
    Type,
    Value,
    Module,
    /// Of a class, an impl, a struct, an enum, an interface: found through what it belongs to, not by its name alone.
    Member,
    /// A name for something of another file: its place in `Outline::imports`.
    Import(usize),
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub name: String,
    /// Where the name is written.
    pub at: Range<usize>,
    pub kind: Kind,
    /// The part of the file the name can be used in. For a member, the body of what it belongs to.
    pub scope: Range<usize>,
    /// For a member, what it belongs to.
    pub owner: Option<String>,
    /// Declared at the top of the file, where other files can reach it.
    pub top: bool,
}

/// What of a module an import names.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Named(String),
    /// JavaScript's `export default`.
    Default,
    /// The module itself: `import * as m`, `import m`, a Go package.
    Whole,
    /// Everything in it, under the names it has there.
    Glob,
}

#[derive(Clone, Debug)]
pub struct Import {
    /// The module as it is written: `./utils/format`, `crate::git`, `..models`, `example.com/app/store`.
    pub module: String,
    pub item: Item,
    /// The name it goes by: in this file, or for other files when it is only passed on (`export … from`).
    pub local: Option<String>,
    /// Other files can get it from this one: `export … from`, `pub use`.
    pub reexport: bool,
}

/// What a file hands out under a name.
#[derive(Clone, PartialEq, Debug)]
pub enum ExportTo {
    /// Something of the file, by the name it has in it.
    Local(String),
    /// Written right there.
    At(usize),
}

#[derive(Clone, Debug)]
pub struct Export {
    pub name: String,
    pub to: ExportTo,
}

/// Something that has members.
#[derive(Clone, Debug)]
pub struct Owner {
    pub name: String,
    pub body: Range<usize>,
    /// What it extends or implements, where its other members may be.
    pub bases: Vec<String>,
}

#[derive(Default, Debug)]
pub struct Outline {
    pub decls: Vec<Decl>,
    pub imports: Vec<Import>,
    pub owners: Vec<Owner>,
    /// `export { a as b }`, `module.exports = { … }`.
    pub exports: Vec<Export>,
    pub default: Option<ExportTo>,
}

fn holds(range: &Range<usize>, offset: usize) -> bool {
    range.start <= offset && offset <= range.end
}

impl Outline {
    /// What `name` stands for at `offset`: the declaration in the smallest part of the file around it and, of
    /// several there, the last one before it (a name declared again hides the one before).
    pub fn visible(&self, name: &str, offset: usize) -> Option<&Decl> {
        let seen = self.decls.iter().filter(|d| d.kind != Kind::Member && d.name == name && holds(&d.scope, offset));
        seen.min_by_key(|d| (d.scope.len(), d.at.start > offset, if d.at.start > offset { d.at.start } else { usize::MAX - d.at.start }))
    }

    /// What other files get as `name`: declared here before brought in from elsewhere.
    pub fn top(&self, name: &str) -> Option<&Decl> {
        let tops = self.decls.iter().filter(|d| d.top && d.kind != Kind::Member && d.name == name);
        tops.min_by_key(|d| matches!(d.kind, Kind::Import(_)))
    }

    pub fn members<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Decl> {
        self.decls.iter().filter(move |d| d.kind == Kind::Member && d.name == name)
    }

    /// The class, impl or the like that `offset` is in.
    pub fn owner_at(&self, offset: usize) -> Option<&Owner> {
        self.owners.iter().filter(|o| holds(&o.body, offset)).min_by_key(|o| o.body.len())
    }

    /// Whether the name written at `at` is itself a declaration, which leads nowhere.
    pub fn declares(&self, at: &Range<usize>) -> bool {
        self.decls.iter().any(|d| d.at == *at && !matches!(d.kind, Kind::Import(_)))
    }
}

/// Read `text` into a tree, or None once `cancel` is set (or for a language whose grammar is not built in).
pub fn parse(lang: Lang, text: &str, cancel: &AtomicBool) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&lang.grammar()?).ok()?;
    let bytes = text.as_bytes();
    let mut stop = |_: &ParseState| if cancel.load(Ordering::Relaxed) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
    let options = ParseOptions::new().progress_callback(&mut stop);
    parser.parse_with_options(&mut |at, _| bytes.get(at..).unwrap_or_default(), None, Some(options))
}

/// A node, with the name its parent has for it.
pub type Step<'t> = (Node<'t>, Option<&'static str>);

/// The nodes from the top of the tree down to the smallest one over byte `at`.
pub fn chain_at(tree: &Tree, at: usize) -> Vec<Step<'_>> {
    let mut cursor = tree.walk();
    let mut chain = vec![(cursor.node(), None)];
    while cursor.goto_first_child_for_byte(at).is_some() {
        let node = cursor.node();
        // Between two children: nothing smaller is here.
        if node.start_byte() > at {
            break;
        }
        chain.push((node, cursor.field_name()));
    }
    chain
}

/// What is between a string's quotes, and where.
pub fn unquoted<'a>(node: Node, src: &'a str) -> Option<(&'a str, Range<usize>)> {
    let range = node.byte_range();
    (range.len() >= 2).then(|| range.start + 1..range.end - 1).and_then(|inner| Some((src.get(inner.clone())?, inner)))
}

/// A Rust path as its names, `a::b::c`: None for one that is not only names (`<T as Trait>::x`).
pub fn rust_segments(node: Node, src: &str) -> Option<Vec<String>> {
    let mut names = vec![];
    let mut node = node;
    loop {
        match node.kind() {
            "identifier" | "type_identifier" | "crate" | "self" | "super" => {
                names.push(src.get(node.byte_range())?.to_string());
                break;
            }
            "scoped_identifier" | "scoped_type_identifier" => {
                names.push(src.get(node.child_by_field_name("name")?.byte_range())?.to_string());
                match node.child_by_field_name("path") {
                    Some(path) => node = path,
                    None => break,
                }
            }
            "generic_type" | "generic_type_with_turbofish" => node = node.child_by_field_name("type")?,
            _ => return None,
        }
    }
    names.reverse();
    Some(names)
}

/// The name of a Rust type as it is written, without what it is generic over or the path to it.
fn rust_type_name(node: Node, src: &str) -> Option<String> {
    let mut node = node;
    loop {
        match node.kind() {
            "type_identifier" | "identifier" => return Some(src.get(node.byte_range())?.to_string()),
            "generic_type" | "reference_type" => node = node.child_by_field_name("type")?,
            "scoped_type_identifier" | "scoped_identifier" => node = node.child_by_field_name("name")?,
            _ => return None,
        }
    }
}

/// The module a JavaScript `require('…')` or `import('…')` names.
pub fn required(value: Node, src: &str) -> Option<(String, Range<usize>)> {
    let call = if value.kind() == "await_expression" { value.named_child(0)? } else { value };
    if call.kind() != "call_expression" {
        return None;
    }
    let function = call.child_by_field_name("function")?;
    if function.kind() != "import" && src.get(function.byte_range()) != Some("require") {
        return None;
    }
    let argument = call.child_by_field_name("arguments")?.named_child(0).filter(|a| a.kind() == "string")?;
    unquoted(argument, src).map(|(text, at)| (text.to_string(), at))
}

/// What `file` declares and brings in. With `only`, just the declarations of that name, for looking through many files.
pub fn outline(lang: Lang, tree: &Tree, text: &str, only: Option<&str>) -> Outline {
    let mut builder = Builder { lang, src: text, only, out: Outline::default() };
    let mut cursor = tree.walk();
    let mut inside: Vec<Step> = vec![];
    loop {
        let node = cursor.node();
        let field = cursor.field_name();
        if builder.visit(node, field, &inside) && cursor.goto_first_child() {
            inside.push((node, field));
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return builder.out;
            }
            inside.pop();
        }
    }
}

struct Builder<'a> {
    lang: Lang,
    src: &'a str,
    only: Option<&'a str>,
    out: Outline,
}

/// The node `up` levels above the one whose ancestors are `inside`: 1 for its parent.
fn above<'t>(inside: &[Step<'t>], up: usize) -> Option<Node<'t>> {
    inside.len().checked_sub(up).and_then(|i| inside.get(i)).map(|step| step.0)
}

impl<'a> Builder<'a> {
    fn text(&self, node: Node) -> &'a str {
        self.src.get(node.byte_range()).unwrap_or("")
    }

    fn wanted(&self, name: &str) -> bool {
        !name.is_empty() && self.only.is_none_or(|only| only == name)
    }

    /// Declare the name written at `name`, for the part of the file that the nodes it is `inside` give it.
    fn declare(&mut self, name: Node, kind: Kind, inside: &[Step]) {
        let text = self.text(name);
        if !self.wanted(text) || name.child_count() > 0 {
            return;
        }
        let scopes = self.lang.scopes();
        let at = inside.iter().rposition(|(node, _)| scopes.contains(&node.kind())).unwrap_or(0);
        let scope = inside.get(at).map_or(0..self.src.len(), |(node, _)| node.byte_range());
        self.out.decls.push(Decl { name: text.to_string(), at: name.byte_range(), kind, scope, owner: None, top: at == 0 });
    }

    fn declare_field(&mut self, node: Node, field: &str, kind: Kind, inside: &[Step]) {
        if let Some(name) = node.child_by_field_name(field) {
            self.declare(name, kind, inside);
        }
    }

    fn member(&mut self, name: Option<Node>, owner: Option<(String, Range<usize>)>) {
        let Some(name) = name.filter(|n| n.child_count() == 0) else { return };
        let text = self.text(name);
        if self.wanted(text) {
            let (owner, scope) = owner.map_or((None, name.byte_range()), |(owner, body)| (Some(owner), body));
            // Written again in the same body (`self.total = …` in each method, a TypeScript overload): the first is it.
            let again = self.out.decls.iter().any(|d| d.kind == Kind::Member && d.scope == scope && d.name == text && d.owner == owner);
            if !again {
                self.out.decls.push(Decl { name: text.to_string(), at: name.byte_range(), kind: Kind::Member, scope, owner, top: false });
            }
        }
    }

    fn own(&mut self, name: Option<String>, body: Range<usize>, bases: Vec<String>) {
        if let Some(name) = name {
            self.out.owners.push(Owner { name, body, bases });
        }
    }

    /// Note something brought in from `module`. `local`: the name it goes by and where that is written; it is
    /// declared in this file when it `binds`.
    fn import(&mut self, module: &str, item: Item, local: Option<(&str, Range<usize>)>, binds: bool, reexport: bool) {
        let index = self.out.imports.len();
        self.out.imports.push(Import { module: module.to_string(), item, local: local.as_ref().map(|l| l.0.to_string()), reexport });
        if let Some((name, at)) = local.filter(|l| binds && self.wanted(l.0)) {
            self.out.decls.push(Decl { name: name.to_string(), at, kind: Kind::Import(index), scope: 0..self.src.len(), owner: None, top: true });
        }
    }

    fn named(&self, node: Node) -> (&'a str, Range<usize>) {
        (self.text(node), node.byte_range())
    }

    /// The names in what a class or interface extends, without what those are generic over.
    fn bases(&self, heritage: Node) -> Vec<String> {
        let mut names = vec![];
        let mut todo = vec![heritage];
        while let Some(node) = todo.pop() {
            match node.kind() {
                "identifier" | "type_identifier" => names.push(self.text(node).to_string()),
                "type_arguments" | "arguments" | "argument_list" if node != heritage => {}
                // `React.Component`: the last name is the class.
                "member_expression" | "attribute" => todo.extend(node.child_by_field_name("property").or(node.child_by_field_name("attribute"))),
                "nested_type_identifier" => todo.extend(node.child_by_field_name("name")),
                // `Generic[T]`: the class, not what it is of.
                "subscript" => todo.extend(node.child_by_field_name("value")),
                _ if names.len() + todo.len() < 32 => {
                    let mut cursor = node.walk();
                    let children: Vec<Node> = node.named_children(&mut cursor).collect();
                    todo.extend(children.into_iter().rev());
                }
                _ => {}
            }
        }
        names
    }

    fn visit(&mut self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        match self.lang {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => self.script(node, field, inside),
            Lang::Rust => self.rust(node, field, inside),
            Lang::Python => self.python(node, field, inside),
            Lang::Go => self.go(node, field, inside),
        }
    }

    // ---------- JavaScript and TypeScript ----------

    fn script(&mut self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        match node.kind() {
            "function_declaration" | "generator_function_declaration" | "function_signature" => self.declare_field(node, "name", Kind::Function, inside),
            "class_declaration" | "abstract_class_declaration" | "class" | "interface_declaration" | "enum_declaration" | "type_alias_declaration" => {
                if node.kind() != "class" {
                    self.declare_field(node, "name", Kind::Type, inside);
                }
                let name = node.child_by_field_name("name").map(|n| self.text(n).to_string());
                let body = node.child_by_field_name("body").unwrap_or(node).byte_range();
                let mut cursor = node.walk();
                let heritage = node.named_children(&mut cursor).find(|c| matches!(c.kind(), "class_heritage" | "extends_type_clause"));
                self.own(name, body, heritage.map(|h| self.bases(h)).unwrap_or_default());
            }
            "internal_module" | "module" => self.declare_field(node, "name", Kind::Module, inside),
            "type_parameter" => self.declare_field(node, "name", Kind::Type, inside),
            "variable_declarator" => self.script_declarator(node),
            "method_definition" | "public_field_definition" | "method_signature" | "property_signature" | "abstract_method_signature" | "enum_assignment" => {
                self.member(node.child_by_field_name("name"), self.script_owner(inside));
            }
            "field_definition" => self.member(node.child_by_field_name("property"), self.script_owner(inside)),
            "pair" => {
                let function =
                    node.child_by_field_name("value").is_some_and(|v| matches!(v.kind(), "function_expression" | "arrow_function" | "generator_function"));
                if function {
                    self.member(node.child_by_field_name("key"), self.script_owner(inside));
                }
            }
            // An enum's members with no value are bare names in its body.
            "property_identifier" if field == Some("name") && above(inside, 1).is_some_and(|p| p.kind() == "enum_body") => {
                self.member(Some(node), self.script_owner(inside));
            }
            "identifier" | "shorthand_property_identifier_pattern" if self.script_binds(field, inside) => self.declare(node, Kind::Value, inside),
            "import_statement" => {
                self.script_import(node);
                return false;
            }
            "export_statement" => self.script_export(node),
            "assignment_expression" if self.only.is_none() => self.script_commonjs(node),
            _ => {}
        }
        true
    }

    /// What a method, field or property belongs to, when that has a name: a class, an interface, an enum, a type
    /// written as an object, or an object kept in a variable.
    fn script_owner(&self, inside: &[Step]) -> Option<(String, Range<usize>)> {
        let holder = above(inside, 1)?;
        let owner = above(inside, 2)?;
        let named = match holder.kind() {
            "class_body" | "interface_body" | "enum_body" => true,
            "object_type" => owner.kind() == "type_alias_declaration",
            "object" => owner.kind() == "variable_declarator",
            _ => false,
        };
        let name = owner.child_by_field_name("name").filter(|n| named && n.child_count() == 0)?;
        Some((self.text(name).to_string(), holder.byte_range()))
    }

    fn script_declarator(&mut self, node: Node) {
        let (Some(name), Some(value)) = (node.child_by_field_name("name"), node.child_by_field_name("value")) else { return };
        // CommonJS: `const x = require('./x')`, `const { a, b: c } = require('./x')`.
        if let Some((module, _)) = required(value, self.src) {
            // `require` hands over what `module.exports` is, as a default import does; `import()` the module itself.
            let whole = if self.text(value).contains("require") { Item::Default } else { Item::Whole };
            match name.kind() {
                "identifier" => self.import(&module, whole, Some(self.named(name)), true, false),
                "object_pattern" => {
                    let mut cursor = name.walk();
                    for part in name.named_children(&mut cursor) {
                        let (key, local) = match part.kind() {
                            "shorthand_property_identifier_pattern" => (part, part),
                            "pair_pattern" => match (part.child_by_field_name("key"), part.child_by_field_name("value")) {
                                (Some(key), Some(value)) if value.kind() == "identifier" => (key, value),
                                _ => continue,
                            },
                            _ => continue,
                        };
                        self.import(&module, Item::Named(self.text(key).to_string()), Some(self.named(local)), true, false);
                    }
                }
                _ => {}
            }
        } else if name.kind() == "identifier" && value.kind() == "object" {
            self.own(Some(self.text(name).to_string()), value.byte_range(), vec![]);
        }
    }

    /// Whether a name is being given a value for the first time: a variable, a parameter, a part of a pattern.
    fn script_binds(&self, field: Option<&'static str>, inside: &[Step]) -> bool {
        let mut field = field;
        for (node, up) in inside.iter().rev() {
            match node.kind() {
                "object_pattern" | "array_pattern" | "rest_pattern" => {}
                "pair_pattern" if field == Some("value") => {}
                "assignment_pattern" | "object_assignment_pattern" if field == Some("left") => {}
                // What `require` brings in is noted as an import instead.
                "variable_declarator" => return field == Some("name") && node.child_by_field_name("value").and_then(|v| required(v, self.src)).is_none(),
                "required_parameter" | "optional_parameter" => return matches!(field, Some("pattern" | "name")),
                "formal_parameters" => return true,
                "arrow_function" | "catch_clause" => return field == Some("parameter"),
                "for_in_statement" => return field == Some("left") && node.child_by_field_name("kind").is_some(),
                _ => return false,
            }
            field = *up;
        }
        false
    }

    fn script_import(&mut self, node: Node) {
        let mut cursor = node.walk();
        let parts: Vec<Node> = node.named_children(&mut cursor).collect();
        let source = node.child_by_field_name("source").or_else(|| parts.iter().find_map(|p| p.child_by_field_name("source")));
        let Some((module, _)) = source.and_then(|s| unquoted(s, self.src)) else { return };
        let mut bound = false;
        for part in parts {
            match part.kind() {
                "import_clause" => {
                    let mut cursor = part.walk();
                    for clause in part.named_children(&mut cursor) {
                        bound = true;
                        match clause.kind() {
                            "identifier" => self.import(module, Item::Default, Some(self.named(clause)), true, false),
                            "namespace_import" => {
                                if let Some(name) = clause.named_child(0) {
                                    self.import(module, Item::Whole, Some(self.named(name)), true, false);
                                }
                            }
                            "named_imports" => {
                                let mut cursor = clause.walk();
                                for spec in clause.named_children(&mut cursor).filter(|s| s.kind() == "import_specifier") {
                                    let Some(name) = spec.child_by_field_name("name") else { continue };
                                    let item = if self.text(name) == "default" { Item::Default } else { Item::Named(self.text(name).to_string()) };
                                    let local = spec.child_by_field_name("alias").unwrap_or(name);
                                    self.import(module, item, Some(self.named(local)), true, false);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                // TypeScript's `import x = require('y')`.
                "import_require_clause" => {
                    if let Some(name) = part.named_child(0).filter(|n| n.kind() == "identifier") {
                        bound = true;
                        self.import(module, Item::Default, Some(self.named(name)), true, false);
                    }
                }
                _ => {}
            }
        }
        // `import './styles.css'`: nothing is named, but the path still leads to a file.
        if !bound {
            self.import(module, Item::Whole, None, false, false);
        }
    }

    fn script_export(&mut self, node: Node) {
        let module = node.child_by_field_name("source").and_then(|s| unquoted(s, self.src)).map(|(text, _)| text);
        let (mut default, mut star) = (false, false);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            match child.kind() {
                "default" => default = true,
                "*" => star = true,
                "export_clause" => {
                    let mut cursor = child.walk();
                    for spec in child.named_children(&mut cursor).filter(|s| s.kind() == "export_specifier") {
                        let Some(name) = spec.child_by_field_name("name") else { continue };
                        let given = spec.child_by_field_name("alias").unwrap_or(name);
                        match module {
                            Some(module) => {
                                let item = if self.text(name) == "default" { Item::Default } else { Item::Named(self.text(name).to_string()) };
                                self.import(module, item, Some(self.named(given)), false, true);
                            }
                            None => self.out.exports.push(Export { name: self.text(given).to_string(), to: ExportTo::Local(self.text(name).to_string()) }),
                        }
                    }
                }
                // `export * as tools from './tools'`.
                "namespace_export" => {
                    if let (Some(module), Some(name)) = (&module, child.named_child(0)) {
                        self.import(module, Item::Whole, Some(self.named(name)), false, true);
                    }
                }
                _ => {}
            }
        }
        if let (true, Some(module)) = (star, &module) {
            self.import(module, Item::Glob, None, false, true);
        }
        if default {
            self.out.default = match (node.child_by_field_name("value"), node.child_by_field_name("declaration")) {
                (Some(value), _) if value.kind() == "identifier" => Some(ExportTo::Local(self.text(value).to_string())),
                (Some(value), _) => Some(ExportTo::At(value.start_byte())),
                (None, Some(declared)) => Some(ExportTo::At(declared.child_by_field_name("name").unwrap_or(declared).start_byte())),
                (None, None) => None,
            };
        }
    }

    /// CommonJS: `module.exports = …`, `exports.name = …`.
    fn script_commonjs(&mut self, node: Node) {
        let (Some(left), Some(right)) = (node.child_by_field_name("left"), node.child_by_field_name("right")) else { return };
        if left.kind() != "member_expression" {
            return;
        }
        let (Some(object), Some(property)) = (left.child_by_field_name("object"), left.child_by_field_name("property")) else { return };
        let local = |b: &Self, value: Node, at: Node| {
            if value.kind() == "identifier" { ExportTo::Local(b.text(value).to_string()) } else { ExportTo::At(at.start_byte()) }
        };
        match (self.text(object), self.text(property)) {
            ("module", "exports") if right.kind() == "object" => {
                let mut cursor = right.walk();
                for part in right.named_children(&mut cursor) {
                    let (name, to) = match part.kind() {
                        "shorthand_property_identifier" => (part, ExportTo::Local(self.text(part).to_string())),
                        "pair" => match (part.child_by_field_name("key"), part.child_by_field_name("value")) {
                            (Some(key), Some(value)) => (key, local(self, value, key)),
                            _ => continue,
                        },
                        "method_definition" => match part.child_by_field_name("name") {
                            Some(name) => (name, ExportTo::At(name.start_byte())),
                            None => continue,
                        },
                        _ => continue,
                    };
                    self.out.exports.push(Export { name: self.text(name).to_string(), to });
                }
            }
            ("module", "exports") => self.out.default = Some(local(self, right, right)),
            ("exports" | "module.exports", name) => self.out.exports.push(Export { name: name.to_string(), to: local(self, right, property) }),
            _ => {}
        }
    }

    // ---------- Rust ----------

    fn rust(&mut self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        match node.kind() {
            "function_item" | "function_signature_item" | "const_item" | "static_item" | "type_item" | "associated_type" => {
                let kind = match node.kind() {
                    "function_item" | "function_signature_item" => Kind::Function,
                    "type_item" | "associated_type" => Kind::Type,
                    _ => Kind::Value,
                };
                // In an impl or a trait it is reached through the type.
                let owner = above(inside, 2).filter(|_| above(inside, 1).is_some_and(|l| l.kind() == "declaration_list")).and_then(|o| self.rust_owner(o));
                match owner {
                    Some(owner) => self.member(node.child_by_field_name("name"), Some(owner)),
                    None => self.declare_field(node, "name", kind, inside),
                }
            }
            "struct_item" | "enum_item" | "union_item" | "trait_item" => {
                self.declare_field(node, "name", Kind::Type, inside);
                if let Some((name, body)) = self.rust_owner(node) {
                    self.own(Some(name), body, vec![]);
                }
            }
            "impl_item" => {
                if let Some((name, body)) = self.rust_owner(node) {
                    let of = node.child_by_field_name("trait").and_then(|t| rust_type_name(t, self.src));
                    self.own(Some(name), body, of.into_iter().collect());
                }
            }
            "mod_item" => self.declare_field(node, "name", Kind::Module, inside),
            "macro_definition" => self.declare_field(node, "name", Kind::Function, inside),
            "enum_variant" | "field_declaration" => {
                let owner = above(inside, 2).and_then(|o| self.rust_owner(o));
                self.member(node.child_by_field_name("name"), owner);
            }
            "type_parameter" => self.declare_field(node, "name", Kind::Type, inside),
            "const_parameter" => self.declare_field(node, "name", Kind::Value, inside),
            "extern_crate_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let local = node.child_by_field_name("alias").unwrap_or(name);
                    self.import("", Item::Named(self.text(name).to_string()), Some(self.named(local)), true, false);
                }
            }
            "use_declaration" => {
                self.rust_use(node);
                return false;
            }
            "identifier" | "shorthand_field_identifier" if self.rust_binds(node, field, inside) => self.declare(node, Kind::Value, inside),
            _ => {}
        }
        true
    }

    /// The name of what has members, and where they are.
    fn rust_owner(&self, node: Node) -> Option<(String, Range<usize>)> {
        let name = match node.kind() {
            "impl_item" => rust_type_name(node.child_by_field_name("type")?, self.src)?,
            "struct_item" | "enum_item" | "union_item" | "trait_item" | "enum_variant" => self.text(node.child_by_field_name("name")?).to_string(),
            _ => return None,
        };
        Some((name, node.child_by_field_name("body").unwrap_or(node).byte_range()))
    }

    /// Every name a `use` brings in, with the whole path to it.
    fn rust_use(&mut self, node: Node) {
        let mut cursor = node.walk();
        let reexport = node.children(&mut cursor).any(|c| c.kind() == "visibility_modifier");
        let Some(argument) = node.child_by_field_name("argument") else { return };
        let mut todo: Vec<(Node, Vec<String>)> = vec![(argument, vec![])];
        while let Some((node, mut path)) = todo.pop() {
            match node.kind() {
                "use_list" => {
                    let mut cursor = node.walk();
                    let children: Vec<Node> = node.named_children(&mut cursor).collect();
                    todo.extend(children.into_iter().rev().map(|child| (child, path.clone())));
                }
                "scoped_use_list" => {
                    match node.child_by_field_name("path").map(|p| rust_segments(p, self.src)) {
                        Some(Some(names)) => path.extend(names),
                        Some(None) => continue,
                        None => {}
                    }
                    todo.extend(node.child_by_field_name("list").map(|list| (list, path)));
                }
                "use_wildcard" => {
                    match node.named_child(0).map(|p| rust_segments(p, self.src)) {
                        Some(Some(names)) => path.extend(names),
                        Some(None) => continue,
                        None => {}
                    }
                    self.import(&path.join("::"), Item::Glob, None, false, reexport);
                }
                _ => {
                    let (whole, local) = match node.kind() {
                        "use_as_clause" => (node.child_by_field_name("path"), node.child_by_field_name("alias")),
                        "scoped_identifier" => (Some(node), node.child_by_field_name("name")),
                        _ => (Some(node), Some(node)),
                    };
                    let (Some(names), Some(local)) = (whole.and_then(|w| rust_segments(w, self.src)), local) else { continue };
                    path.extend(names);
                    // `use a::b::{self}` names `b`.
                    if path.len() > 1 && path.last().is_some_and(|l| l == "self") {
                        path.pop();
                    }
                    let Some(name) = path.pop() else { continue };
                    let local = if self.text(local) == "self" { (name.as_str(), local.byte_range()) } else { self.named(local) };
                    let local = (local.0 != "_").then_some(local);
                    self.import(&path.join("::"), Item::Named(name.clone()), local, true, reexport);
                }
            }
        }
    }

    /// Whether a name in a pattern is a new variable. One that starts with a capital is a constant or a variant
    /// being matched, as Rust itself reads it.
    fn rust_binds(&self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        let variable = self.text(node).starts_with(|c: char| c.is_lowercase() || c == '_');
        let mut field = field;
        for (above, up) in inside.iter().rev() {
            match above.kind() {
                "tuple_pattern" | "slice_pattern" | "ref_pattern" | "mut_pattern" | "reference_pattern" | "captured_pattern" | "or_pattern" => {}
                "tuple_struct_pattern" | "struct_pattern" if field != Some("type") => {}
                // In `Point { x: left }` the field is `x`; in `Point { x }` it is the variable too.
                "field_pattern" if field != Some("name") || node.kind() == "shorthand_field_identifier" => {}
                "let_declaration" | "for_expression" | "let_condition" => return field == Some("pattern") && variable,
                "parameter" => return field == Some("pattern"),
                "closure_parameters" => return true,
                "match_pattern" => return field != Some("condition") && variable,
                _ => return false,
            }
            field = *up;
        }
        false
    }

    // ---------- Python ----------

    fn python(&mut self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        match node.kind() {
            "function_definition" => match self.python_class(inside, true) {
                Some(owner) => self.member(node.child_by_field_name("name"), Some(owner)),
                None => self.declare_field(node, "name", Kind::Function, inside),
            },
            "class_definition" => {
                self.declare_field(node, "name", Kind::Type, inside);
                let name = node.child_by_field_name("name").map(|n| self.text(n).to_string());
                let bases = node.child_by_field_name("superclasses").map(|s| self.bases(s)).unwrap_or_default();
                self.own(name, node.child_by_field_name("body").unwrap_or(node).byte_range(), bases);
            }
            "import_statement" => {
                self.python_import(node);
                return false;
            }
            "import_from_statement" => {
                self.python_from(node);
                return false;
            }
            "identifier" if self.python_binds(field, inside) => match self.python_class(inside, true) {
                Some(owner) => self.member(Some(node), Some(owner)),
                None => self.declare(node, Kind::Value, inside),
            },
            // `self.total = 0` gives the class a member.
            "attribute" if field == Some("left") && above(inside, 1).is_some_and(|p| p.kind() == "assignment") => {
                let own = node.child_by_field_name("object").is_some_and(|o| self.text(o) == "self");
                if let (true, Some(owner)) = (own, self.python_class(inside, false)) {
                    self.member(node.child_by_field_name("attribute"), Some(owner));
                }
            }
            _ => {}
        }
        true
    }

    /// The class something is in: with `directly`, only when no function is between them.
    fn python_class(&self, inside: &[Step], directly: bool) -> Option<(String, Range<usize>)> {
        let scopes = self.lang.scopes();
        let mut around = inside.iter().rev().map(|step| step.0).filter(|node| scopes.contains(&node.kind()));
        let class = if directly { around.next().filter(|n| n.kind() == "class_definition")? } else { around.find(|n| n.kind() == "class_definition")? };
        Some((self.text(class.child_by_field_name("name")?).to_string(), class.child_by_field_name("body").unwrap_or(class).byte_range()))
    }

    fn python_binds(&self, field: Option<&'static str>, inside: &[Step]) -> bool {
        let mut field = field;
        for (node, up) in inside.iter().rev() {
            match node.kind() {
                "pattern_list" | "tuple_pattern" | "list_pattern" | "list_splat_pattern" | "dictionary_splat_pattern" | "as_pattern_target" => {}
                "as_pattern" | "except_clause" => return field == Some("alias"),
                "assignment" | "for_statement" | "for_in_clause" => return field == Some("left"),
                "named_expression" | "default_parameter" | "typed_default_parameter" => return field == Some("name"),
                "typed_parameter" => return field != Some("type"),
                "parameters" | "lambda_parameters" => return true,
                _ => return false,
            }
            field = *up;
        }
        false
    }

    /// `import a.b.c` makes `a` a name for the package `a`; `import a.b.c as m` makes `m` the module itself.
    fn python_import(&mut self, node: Node) {
        let mut cursor = node.walk();
        for name in node.named_children(&mut cursor) {
            match name.kind() {
                "dotted_name" => {
                    if let Some(first) = name.named_child(0) {
                        self.import(self.text(first), Item::Whole, Some(self.named(first)), true, false);
                    }
                }
                "aliased_import" => {
                    if let (Some(module), Some(alias)) = (name.child_by_field_name("name"), name.child_by_field_name("alias")) {
                        self.import(self.text(module), Item::Whole, Some(self.named(alias)), true, false);
                    }
                }
                _ => {}
            }
        }
    }

    fn python_from(&mut self, node: Node) {
        let Some(from) = node.child_by_field_name("module_name") else { return };
        let module = self.text(from).split_whitespace().collect::<String>();
        let mut cursor = node.walk();
        for (i, child) in node.children(&mut cursor).enumerate() {
            match child.kind() {
                "wildcard_import" => self.import(&module, Item::Glob, None, false, false),
                "dotted_name" | "aliased_import" if node.field_name_for_child(i as u32) == Some("name") => {
                    let name = child.child_by_field_name("name").unwrap_or(child);
                    let local = child.child_by_field_name("alias").unwrap_or(child);
                    self.import(&module, Item::Named(self.text(name).to_string()), Some(self.named(local)), true, false);
                }
                _ => {}
            }
        }
    }

    // ---------- Go ----------

    fn go(&mut self, node: Node, field: Option<&'static str>, inside: &[Step]) -> bool {
        match node.kind() {
            "function_declaration" => self.declare_field(node, "name", Kind::Function, inside),
            "method_declaration" => {
                let owner = self.go_receiver(node).map(|name| (name, node.byte_range()));
                self.member(node.child_by_field_name("name"), owner);
            }
            "type_spec" | "type_alias" => {
                self.declare_field(node, "name", Kind::Type, inside);
                self.own(node.child_by_field_name("name").map(|n| self.text(n).to_string()), node.byte_range(), vec![]);
            }
            "field_declaration" | "method_elem" | "method_spec" => {
                let of = inside.iter().rev().take(4).map(|step| step.0).find(|n| n.kind() == "type_spec");
                let owner = of.and_then(|t| Some((self.text(t.child_by_field_name("name")?).to_string(), t.byte_range())));
                let mut cursor = node.walk();
                let names: Vec<Node> = node.children_by_field_name("name", &mut cursor).collect();
                for name in names {
                    self.member(Some(name), owner.clone());
                }
            }
            "import_spec" => self.go_import(node),
            "identifier" if self.go_binds(field, inside) => self.declare(node, Kind::Value, inside),
            _ => {}
        }
        true
    }

    /// The type a method is of: `func (s *Server) Start()` is `Server`'s.
    fn go_receiver(&self, method: Node) -> Option<String> {
        let mut of = method.child_by_field_name("receiver")?.named_child(0)?.child_by_field_name("type")?;
        loop {
            match of.kind() {
                "type_identifier" => return Some(self.text(of).to_string()),
                "pointer_type" | "parenthesized_type" => of = of.named_child(0)?,
                "generic_type" => of = of.child_by_field_name("type")?,
                _ => return None,
            }
        }
    }

    fn go_import(&mut self, node: Node) {
        let Some((path, at)) = node.child_by_field_name("path").and_then(|p| unquoted(p, self.src)) else { return };
        match node.child_by_field_name("name") {
            Some(name) if name.kind() == "dot" => self.import(path, Item::Glob, None, false, false),
            Some(name) if name.kind() == "blank_identifier" => self.import(path, Item::Whole, None, false, false),
            Some(name) => self.import(path, Item::Whole, Some(self.named(name)), true, false),
            None => {
                // A package is named after its folder, or the one above a version: `example.com/api/v2` is `api`.
                let mut parts = path.rsplit('/');
                let last = parts.next().unwrap_or(path);
                let version = last.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
                let name = if version { parts.next().unwrap_or(last) } else { last };
                self.import(path, Item::Whole, Some((name, at)), true, false);
            }
        }
    }

    fn go_binds(&self, field: Option<&'static str>, inside: &[Step]) -> bool {
        let Some((parent, up)) = inside.last() else { return false };
        match parent.kind() {
            "const_spec" | "var_spec" | "parameter_declaration" | "variadic_parameter_declaration" | "type_parameter_declaration" => field == Some("name"),
            "expression_list" => {
                let Some(holder) = above(inside, 2) else { return false };
                let declares = |holder: Node| {
                    let mut cursor = holder.walk();
                    holder.children(&mut cursor).any(|c| c.kind() == ":=")
                };
                match holder.kind() {
                    "short_var_declaration" => *up == Some("left"),
                    "range_clause" | "receive_statement" => *up == Some("left") && declares(holder),
                    "type_switch_statement" => *up == Some("alias"),
                    _ => false,
                }
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lang: Lang, text: &str) -> Outline {
        let tree = parse(lang, text, &AtomicBool::new(false)).expect("a grammar is built in for every language");
        outline(lang, &tree, text, None)
    }

    /// Each declaration as "name:Kind" (a member as "Owner.name"), in the order written.
    fn names(outline: &Outline) -> Vec<String> {
        let label = |d: &Decl| match (&d.kind, &d.owner) {
            (Kind::Member, Some(owner)) => format!("{owner}.{}", d.name),
            (Kind::Member, None) => format!(".{}", d.name),
            (Kind::Import(_), _) => format!("{}:Import", d.name),
            (kind, _) => format!("{}:{kind:?}", d.name),
        };
        outline.decls.iter().map(label).collect()
    }

    fn imports(outline: &Outline) -> Vec<String> {
        let one = |i: &Import| {
            let item = match &i.item {
                Item::Named(name) => name.clone(),
                Item::Default => "default".into(),
                Item::Whole => "*".into(),
                Item::Glob => "**".into(),
            };
            format!("{}<{}>{}{}", i.local.as_deref().unwrap_or("-"), i.module, item, if i.reexport { "!" } else { "" })
        };
        outline.imports.iter().map(one).collect()
    }

    #[test]
    fn typescript_declarations_members_and_imports() {
        let text = r#"
import React, { useState as state, type FC } from 'react';
import * as tools from "./tools";
import './app.css';
export { helper as help } from './helper';
export * from './all';
export const limit = 10, { a, b: [c] } = options;
export default function main(first: string, { second = 1 }, ...rest) { let inner; }
export abstract class Shape<T> extends Base<T> implements Drawable {
  private size = 1;
  constructor(public name: string) { super(); }
  area(): number { return 0; }
  static make = () => new Shape();
}
interface Drawable extends A, ns.B { draw(): void; colour: string }
type Point = { x: number; move(): void };
enum Colour { Red, Green = 2 }
const api = { get() {}, post: async () => {}, base: '/' };
namespace Tools { export function run() {} }
declare function ambient(x: number): void;
for (const item of items) { use(item); }
try {} catch (problem) {}
const later = (value) => value;
"#;
        let o = read(Lang::TypeScript, text);
        assert_eq!(
            names(&o),
            [
                "React:Import",
                "state:Import",
                "FC:Import",
                "tools:Import",
                "limit:Value",
                "a:Value",
                "c:Value",
                "main:Function",
                "first:Value",
                "second:Value",
                "rest:Value",
                "inner:Value",
                "Shape:Type",
                "T:Type",
                "Shape.size",
                "Shape.constructor",
                "name:Value",
                "Shape.area",
                "Shape.make",
                "Drawable:Type",
                "Drawable.draw",
                "Drawable.colour",
                "Point:Type",
                "Point.x",
                "Point.move",
                "Colour:Type",
                "Colour.Red",
                "Colour.Green",
                "api:Value",
                "api.get",
                "api.post",
                "Tools:Module",
                "run:Function",
                "ambient:Function",
                "x:Value",
                "item:Value",
                "problem:Value",
                "later:Value",
                "value:Value",
            ]
        );
        assert_eq!(
            imports(&o),
            ["React<react>default", "state<react>useState", "FC<react>FC", "tools<./tools>*", "-<./app.css>*", "help<./helper>helper!", "-<./all>**!"]
        );
        assert_eq!(o.default, Some(ExportTo::At(text.find("main").unwrap())));
        let shape = o.owners.iter().find(|w| w.name == "Shape").unwrap();
        assert_eq!(shape.bases, ["Base", "Drawable"]);
        assert_eq!(o.owners.iter().find(|w| w.name == "Drawable").unwrap().bases, ["A", "B"]);
        // What a file hands to others is at its top; what is in a function is not.
        let top = |name: &str| o.decls.iter().find(|d| d.name == name).unwrap().top;
        assert!(top("limit") && top("main") && top("Shape") && top("ambient") && !top("inner") && !top("first") && !top("run"));
    }

    #[test]
    fn javascript_commonjs_and_export_lists() {
        let text = r#"
const fs = require('fs');
const { join, resolve: abs } = require("path");
const lazy = await import('./lazy.js');
function one() {}
class Two { #secret = 1; go() {} }
export { one, Two as Second };
module.exports = { one, two: Two, three() {}, four: function () {} };
exports.five = () => {};
"#;
        let o = read(Lang::JavaScript, text);
        assert_eq!(
            names(&o),
            ["fs:Import", "join:Import", "abs:Import", "lazy:Import", "one:Function", "Two:Type", "Two.#secret", "Two.go", ".three", ".four"]
        );
        assert_eq!(imports(&o), ["fs<fs>default", "join<path>join", "abs<path>resolve", "lazy<./lazy.js>*"]);
        let exports: Vec<String> = o.exports.iter().map(|e| format!("{}={:?}", e.name, e.to)).collect();
        assert_eq!(exports.len(), 7, "{exports:?}");
        assert!(exports.contains(&"Second=Local(\"Two\")".to_string()) && exports.contains(&"two=Local(\"Two\")".to_string()), "{exports:?}");
        assert!(matches!(o.exports.iter().find(|e| e.name == "five").map(|e| &e.to), Some(ExportTo::At(_))));

        let o = read(Lang::JavaScript, "const run = () => {};\nmodule.exports = run;\n");
        assert_eq!(o.default, Some(ExportTo::Local("run".into())));
        let o = read(Lang::JavaScript, "export default class {}\n");
        assert!(matches!(o.default, Some(ExportTo::At(_))));
    }

    #[test]
    fn rust_items_members_patterns_and_uses() {
        let text = r#"
use std::{fmt::{self, Display}, collections::HashMap as Map, io::*};
pub use crate::git::DiffBase;
use super::paths;
extern crate alloc as heap;
mod inner;
mod here { pub fn nested() {} }
const LIMIT: usize = 4;
static NAME: &str = "x";
macro_rules! shout { () => {} }
pub struct Point<T> { pub x: T, y: T }
enum Shape { Circle(f32), Square { side: f32 } }
trait Area { type Unit; fn area(&self) -> f32; fn twice(&self) -> f32 { 0. } }
impl<T> Point<T> { const ZERO: i32 = 0; pub fn new(x: T, y: T) -> Self { let (a, mut b) = (x, y); Point { x: a, y: b } } }
impl Area for Shape { type Unit = f32; fn area(&self) -> f32 {
    match self { Shape::Circle(radius) => *radius, Shape::Square { side } => *side, None => 0. }
} }
fn free<'a, U: Display, const N: usize>(items: &'a [U; N]) {
    for (index, item) in items.iter().enumerate() { if let Some(found) = look(index) { let _ = |left, right: U| left; } }
}
"#;
        let o = read(Lang::Rust, text);
        assert_eq!(
            names(&o),
            [
                "fmt:Import",
                "Display:Import",
                "Map:Import",
                "DiffBase:Import",
                "paths:Import",
                "heap:Import",
                "inner:Module",
                "here:Module",
                "nested:Function",
                "LIMIT:Value",
                "NAME:Value",
                "shout:Function",
                "Point:Type",
                "T:Type",
                "Point.x",
                "Point.y",
                "Shape:Type",
                "Shape.Circle",
                "Shape.Square",
                "Square.side",
                "Area:Type",
                "Area.Unit",
                "Area.area",
                "Area.twice",
                "T:Type",
                "Point.ZERO",
                "Point.new",
                "x:Value",
                "y:Value",
                "a:Value",
                "b:Value",
                "Shape.Unit",
                "Shape.area",
                "radius:Value",
                "side:Value",
                "free:Function",
                "U:Type",
                "N:Value",
                "items:Value",
                "index:Value",
                "item:Value",
                "found:Value",
                "left:Value",
                "right:Value",
            ]
        );
        let mut seen = imports(&o);
        seen.sort();
        assert_eq!(
            seen,
            [
                "-<std::io>**",
                "DiffBase<crate::git>DiffBase!",
                "Display<std::fmt>Display",
                "Map<std::collections>HashMap",
                "fmt<std>fmt",
                "heap<>alloc",
                "paths<super>paths"
            ]
        );
        assert_eq!(o.owners.iter().filter(|w| w.name == "Point").count(), 2, "the struct and its impl");
        assert_eq!(o.owners.iter().find(|w| w.name == "Shape" && !w.bases.is_empty()).unwrap().bases, ["Area"]);
        assert!(o.decls.iter().find(|d| d.name == "nested").unwrap().top, "an inline module's items are reached by its path");
    }

    #[test]
    fn python_names_members_and_imports() {
        let text = r#"
import os, a.b.c
import numpy.linalg as la
from . import sibling
from ..models import User as Account, Role
from helpers import *
LIMIT = 3
first, (second, *others) = values
class Base(abc.ABC, Generic[T]):
    kind = "base"
    def __init__(self, name: str, size=1, *args, **options):
        self.name = name
        local = size
    @property
    def label(self): return self.name
def free(x, y: int = 2):
    for i, row in enumerate(x):
        with open(row) as handle: pass
    try: pass
    except ValueError as problem: pass
    squares = [n * n for n in x if (m := n)]
    return lambda z: z
"#;
        let o = read(Lang::Python, text);
        assert_eq!(
            names(&o),
            [
                "os:Import",
                "a:Import",
                "la:Import",
                "sibling:Import",
                "Account:Import",
                "Role:Import",
                "LIMIT:Value",
                "first:Value",
                "second:Value",
                "others:Value",
                "Base:Type",
                "Base.kind",
                "Base.__init__",
                "self:Value",
                "name:Value",
                "size:Value",
                "args:Value",
                "options:Value",
                "Base.name",
                "local:Value",
                "Base.label",
                "self:Value",
                "free:Function",
                "x:Value",
                "y:Value",
                "i:Value",
                "row:Value",
                "handle:Value",
                "problem:Value",
                "squares:Value",
                "n:Value",
                "m:Value",
                "z:Value",
            ]
        );
        assert_eq!(imports(&o), ["os<os>*", "a<a>*", "la<numpy.linalg>*", "sibling<.>sibling", "Account<..models>User", "Role<..models>Role", "-<helpers>**"]);
        assert_eq!(o.owners[0].bases, ["ABC", "Generic"]);
    }

    #[test]
    fn go_declarations_methods_and_imports() {
        let text = r#"
package store

import (
	"fmt"
	str "strings"
	. "math"
	_ "embed"
	"example.com/app/api/v2"
)

const Limit, other = 3, 4
var ready bool

type Store struct {
	Name, path string
	items    map[string]int
}

type Reader interface {
	Read(key string) (int, error)
}

func New(name string, extra ...int) *Store { return &Store{Name: name} }

func (s *Store) Get(key string) (value int, ok bool) {
	for i, item := range s.items { _ = i; _ = item }
	count := len(key)
	if err := check(); err != nil { return }
	return count, true
}

func Map[T any](in []T) []T { return in }
"#;
        let o = read(Lang::Go, text);
        assert_eq!(
            names(&o),
            [
                "fmt:Import",
                "str:Import",
                "api:Import",
                "Limit:Value",
                "other:Value",
                "ready:Value",
                "Store:Type",
                "Store.Name",
                "Store.path",
                "Store.items",
                "Reader:Type",
                "Reader.Read",
                "key:Value",
                "New:Function",
                "name:Value",
                "extra:Value",
                "Store.Get",
                "s:Value",
                "key:Value",
                "value:Value",
                "ok:Value",
                "i:Value",
                "item:Value",
                "count:Value",
                "err:Value",
                "Map:Function",
                "T:Value",
                "in:Value",
            ]
        );
        assert_eq!(imports(&o), ["fmt<fmt>*", "str<strings>*", "-<math>**", "-<embed>*", "api<example.com/app/api/v2>*"]);
    }

    #[test]
    fn a_name_stands_for_the_nearest_declaration_around_it() {
        let text = "const x = 1;\nfunction f(x) {\n  { let x = 2; x; }\n  return x;\n}\nx;\n";
        let o = read(Lang::JavaScript, text);
        let at = |nth: usize| text.match_indices('x').nth(nth).unwrap().0;
        let seen = |nth: usize| o.visible("x", at(nth)).map(|d| d.at.start);
        assert_eq!(seen(3), Some(at(2)), "the block's own");
        assert_eq!(seen(4), Some(at(1)), "the parameter");
        assert_eq!(seen(5), Some(at(0)), "the file's");
        assert!(o.visible("y", at(5)).is_none());

        // Declared again in the same place: the one before the use.
        let text = "fn f() {\n    let n = 1;\n    let n = n + 1;\n    n\n}\n";
        let o = read(Lang::Rust, text);
        let at = |nth: usize| text.match_indices("n").filter(|(i, _)| !text[*i..].starts_with("n f")).nth(nth).unwrap().0;
        assert_eq!(o.visible("n", at(3)).map(|d| d.at.start), Some(at(1)));
        assert_eq!(o.visible("n", at(2)).map(|d| d.at.start), Some(at(1)), "the name being declared is its own");
    }

    #[test]
    fn only_the_wanted_name_is_kept() {
        let text = "function a() {}\nfunction b() {}\nclass C { b() {} }\n";
        let tree = parse(Lang::JavaScript, text, &AtomicBool::new(false)).unwrap();
        let o = outline(Lang::JavaScript, &tree, text, Some("b"));
        assert_eq!(names(&o), ["b:Function", "C.b"]);
    }

    #[test]
    fn code_nested_deeper_than_the_stack_is_read() {
        let depth = 60_000;
        let text = format!("const deep = {}1{};\nfunction after() {{}}\n", "[".repeat(depth), "]".repeat(depth));
        let o = read(Lang::JavaScript, &text);
        assert_eq!(names(&o), ["deep:Value", "after:Function"]);
        let tree = parse(Lang::JavaScript, &text, &AtomicBool::new(false)).unwrap();
        assert!(chain_at(&tree, text.find('1').unwrap()).len() > depth);
    }

    #[test]
    fn parsing_stops_when_cancelled() {
        let text = "function f() {}\n".repeat(20_000);
        assert!(parse(Lang::JavaScript, &text, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn languages_by_file_name() {
        for (name, lang) in
            [("a.ts", Lang::TypeScript), ("a.d.ts", Lang::TypeScript), ("A.TSX", Lang::Tsx), ("a.mjs", Lang::JavaScript), ("a.jsx", Lang::JavaScript)]
        {
            assert_eq!(Lang::of(Path::new(name)), Some(lang), "{name}");
        }
        for name in ["a.md", "Makefile", "a.json", "a.vue"] {
            assert_eq!(Lang::of(Path::new(name)), None, "{name}");
        }
        assert!(Lang::Tsx.shares(Lang::JavaScript) && !Lang::Rust.shares(Lang::Go));
    }
}
