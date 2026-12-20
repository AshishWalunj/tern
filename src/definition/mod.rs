//! Go to definition: where the name or the import path at a place in a source file leads.
//!
//! There is no language server and nothing is indexed. A lookup reads the file's syntax tree with the parser the
//! editor already colours code with, then follows the name: to its declaration in the file, through an import to
//! the file it comes from, and only when asked to (`deep`: a click or the command, never the pointer moving) by
//! looking through the project for a declaration of that name. So it costs nothing until it is asked, and it
//! knows names and files but not types: `user.save()` leads to a `save` it can find, not to the one `user` has.

mod modules;
mod outline;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use ignore::WalkState;
use tree_sitter::{Node, Tree};

pub use outline::Lang;
use outline::{ExportTo, Import, Item, Kind, Outline, Step, chain_at, rust_segments, unquoted};

/// A file longer than this is not looked in: it is a bundle or generated, and reading it would take seconds.
pub const MAX_SOURCE: usize = 2 << 20;
/// The most files read while following one name through imports.
const MAX_FOLLOWED: usize = 64;
/// How many steps a name is followed through, so files that import each other end. A name passed on by three
/// crates in turn (`pub use` in each) takes about a dozen.
const MAX_DEPTH: u8 = 24;
/// The most steps one lookup takes in all: files that each pass on everything from many others (`export *`)
/// multiply the ways to follow a name.
const MAX_STEPS: u32 = 20_000;
/// The most times the project is looked through for one lookup, and the most places kept from it.
const MAX_SEARCHES: u8 = 2;
const MAX_FOUND: usize = 64;

/// A place in a file: line and column from 0, the column in characters.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// Nothing to follow here: a blank, a keyword, a comment, a name where it is declared.
    Nothing,
    /// `origin`: the characters that lead to `place`. `others`: how many more declarations there are of it, when
    /// which one is meant can't be told; `place` is the nearest.
    Place { origin: Range<usize>, name: String, place: Place, others: usize },
    /// A name with no declaration found, or (`file`) an import path with no file.
    Missing { origin: Range<usize>, name: String, file: bool },
}

/// What the pointer is on.
enum Ref {
    /// A module as an import writes it.
    Module(String),
    /// A name on its own.
    Name(String),
    /// A name of something else: `this.name`, `store.name`, `Store { name: … }`.
    Member(String, Of),
    /// A Rust path, up to the name pointed at: `crate::git::status`.
    Path(Vec<String>),
    /// One of the names an import or export lists, from the module beside it.
    From { module: String, name: String },
}

/// What a member is of.
enum Of {
    /// The class or impl around it.
    This,
    Name(String),
    /// A type, by its name.
    Type(String),
    /// A Python module written with dots: `os.path`.
    Dotted(String),
    Unknown,
}

struct Pointed {
    at: Range<usize>,
    what: Ref,
}

fn up<'t>(chain: &[Step<'t>], levels: usize) -> Option<Step<'t>> {
    chain.len().checked_sub(levels + 1).and_then(|i| chain.get(i)).copied()
}

fn text_of<'a>(node: Node, src: &'a str) -> &'a str {
    src.get(node.byte_range()).unwrap_or("")
}

fn pointed_at(lang: Lang, tree: &Tree, src: &str, offset: usize) -> Option<Pointed> {
    let read = |offset: usize| {
        let chain = chain_at(tree, offset);
        match lang {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => script_ref(&chain, src),
            Lang::Rust => rust_ref(&chain, src),
            Lang::Python => python_ref(&chain, src),
            Lang::Go => go_ref(&chain, src),
        }
    };
    // The offset is where a click would put the caret: at the end of a name, the name is the one before it.
    read(offset).or_else(|| offset.checked_sub(1).and_then(read))
}

fn script_ref(chain: &[Step], src: &str) -> Option<Pointed> {
    let (leaf, field) = *chain.last()?;
    let (parent, parent_field) = up(chain, 1)?;
    let text = text_of(leaf, src).to_string();
    let object = |node: Option<Node>| match node {
        Some(n) if matches!(n.kind(), "this" | "super") => Of::This,
        Some(n) if n.kind() == "identifier" => Of::Name(text_of(n, src).to_string()),
        _ => Of::Unknown,
    };
    let what = match (leaf.kind(), parent.kind()) {
        ("string_fragment", _) => {
            let (holder, _) = up(chain, 2)?;
            let (spec, at) = unquoted(parent, src)?;
            let imported = match holder.kind() {
                "import_statement" | "export_statement" | "import_require_clause" => parent_field == Some("source"),
                "arguments" => up(chain, 3).and_then(|(call, _)| outline::required(call, src)).is_some_and(|(_, arg)| arg == at),
                _ => false,
            };
            return imported.then(|| Pointed { at, what: Ref::Module(spec.to_string()) });
        }
        // Either name of `a as b` in an import is the same thing.
        ("identifier", "import_specifier") => Ref::Name(text_of(parent.child_by_field_name("alias").or(parent.child_by_field_name("name"))?, src).to_string()),
        ("identifier", "export_specifier") => {
            let name = text_of(parent.child_by_field_name("name")?, src).to_string();
            let source = up(chain, 3).and_then(|(statement, _)| statement.child_by_field_name("source")).and_then(|s| unquoted(s, src));
            match source {
                Some((module, _)) => Ref::From { module: module.to_string(), name },
                None => Ref::Name(name),
            }
        }
        ("type_identifier", "nested_type_identifier") if field == Some("name") => Ref::Member(text, object(parent.child_by_field_name("module"))),
        ("identifier" | "type_identifier" | "shorthand_property_identifier", _) => Ref::Name(text),
        ("property_identifier" | "private_property_identifier", "member_expression") if field == Some("property") => {
            Ref::Member(text, object(parent.child_by_field_name("object")))
        }
        _ => return None,
    };
    Some(Pointed { at: leaf.byte_range(), what })
}

fn rust_ref(chain: &[Step], src: &str) -> Option<Pointed> {
    let (leaf, field) = *chain.last()?;
    let (parent, _) = up(chain, 1)?;
    let text = text_of(leaf, src).to_string();
    // The type a struct is built or matched as: two levels above one of its fields.
    let of_struct = |field: &str| up(chain, 3).or(up(chain, 2)).and_then(|(node, _)| rust_segments(node.child_by_field_name(field)?, src)?.pop());
    let what = match (leaf.kind(), parent.kind()) {
        ("field_identifier", "field_expression") => {
            let of = match parent.child_by_field_name("value") {
                Some(v) if v.kind() == "self" => Of::This,
                Some(v) if v.kind() == "identifier" => Of::Name(text_of(v, src).to_string()),
                _ => Of::Unknown,
            };
            Ref::Member(text, of)
        }
        ("field_identifier", "field_initializer") => Ref::Member(text, up(chain, 3).and_then(|_| of_struct("name")).map_or(Of::Unknown, Of::Type)),
        ("field_identifier", "field_pattern") => {
            Ref::Member(text, up(chain, 2).and_then(|(node, _)| rust_segments(node.child_by_field_name("type")?, src)?.pop()).map_or(Of::Unknown, Of::Type))
        }
        ("identifier", "mod_item") if field == Some("name") && parent.child_by_field_name("body").is_none() => Ref::Module(text),
        ("identifier" | "type_identifier" | "crate" | "super", "token_tree") => rust_token_ref(leaf, src),
        ("identifier" | "type_identifier" | "crate" | "super", _) => {
            let (mut names, used) = rust_path_at(chain, src)?;
            let alone = names.len() == 1 && !used && !matches!(names[0].as_str(), "crate" | "super");
            if alone { Ref::Name(names.remove(0)) } else { Ref::Path(names) }
        }
        _ => return None,
    };
    Some(Pointed { at: leaf.byte_range(), what })
}

/// The path that ends at the name pointed at, and whether it is in a `use`: in `use a::{b::c, d}`, `c` is
/// `a::b::c`, and `b` is `a::b`.
fn rust_path_at(chain: &[Step], src: &str) -> Option<(Vec<String>, bool)> {
    let (leaf, mut field) = *chain.last()?;
    let mut names = vec![text_of(leaf, src).to_string()];
    let before = |path: Option<Node>, names: &mut Vec<String>| {
        let Some(path) = path else { return Some(()) };
        let mut whole = rust_segments(path, src)?;
        whole.append(names);
        *names = whole;
        Some(())
    };
    for (above, up_field) in chain[..chain.len() - 1].iter().rev() {
        match above.kind() {
            "scoped_identifier" | "scoped_type_identifier" if field == Some("name") => before(above.child_by_field_name("path"), &mut names)?,
            "scoped_use_list" if field == Some("list") => before(above.child_by_field_name("path"), &mut names)?,
            "use_as_clause" if field == Some("alias") => names = rust_segments(above.child_by_field_name("path")?, src)?,
            "scoped_identifier" | "scoped_type_identifier" | "scoped_use_list" | "use_as_clause" => {}
            "generic_type" | "generic_type_with_turbofish" | "use_list" | "use_wildcard" => {}
            "use_declaration" => return Some((names, true)),
            _ => break,
        }
        field = *up_field;
    }
    Some((names, false))
}

/// Inside a macro's brackets code is only a row of tokens: `a::b::c` and `x.name` are read back from them.
fn rust_token_ref(leaf: Node, src: &str) -> Ref {
    let text = text_of(leaf, src).to_string();
    let before = leaf.prev_sibling();
    if before.is_some_and(|dot| dot.kind() == ".") {
        let own = before.and_then(|dot| dot.prev_sibling()).is_some_and(|n| n.kind() == "self");
        return Ref::Member(text, if own { Of::This } else { Of::Unknown });
    }
    let mut names = vec![text];
    let mut node = leaf;
    while names.len() < 16
        && let Some(name) = node.prev_sibling().filter(|s| s.kind() == "::").and_then(|s| s.prev_sibling())
        && matches!(name.kind(), "identifier" | "crate" | "super" | "self")
    {
        names.insert(0, text_of(name, src).to_string());
        node = name;
    }
    if names.len() == 1 { Ref::Name(names.remove(0)) } else { Ref::Path(names) }
}

fn python_ref(chain: &[Step], src: &str) -> Option<Pointed> {
    let (leaf, field) = *chain.last()?;
    let (parent, parent_field) = up(chain, 1)?;
    if leaf.kind() != "identifier" {
        return None;
    }
    let text = text_of(leaf, src).to_string();
    let what = match parent.kind() {
        // In an import a dotted name is a module, up to the part pointed at.
        "dotted_name" => {
            let mut cursor = parent.walk();
            let parts: Vec<&str> = parent.named_children(&mut cursor).take_while(|n| n.start_byte() <= leaf.start_byte()).map(|n| text_of(n, src)).collect();
            let upto = parts.join(".");
            let (mut holder, mut role) = (up(chain, 2)?.0, parent_field);
            let mut dots = "";
            if matches!(holder.kind(), "relative_import" | "aliased_import") {
                if holder.kind() == "relative_import" {
                    dots = holder.named_child(0).filter(|p| p.kind() == "import_prefix").map_or("", |p| text_of(p, src));
                }
                role = up(chain, 2)?.1;
                holder = up(chain, 3)?.0;
            }
            match (holder.kind(), role) {
                ("import_statement", _) => Ref::Module(upto),
                ("import_from_statement", Some("module_name")) => Ref::Module(format!("{dots}{upto}")),
                ("import_from_statement", Some("name")) => {
                    let module: String = text_of(holder.child_by_field_name("module_name")?, src).split_whitespace().collect();
                    Ref::From { module, name: text }
                }
                _ => Ref::Name(text),
            }
        }
        "attribute" if field == Some("attribute") => {
            let of = match parent.child_by_field_name("object") {
                Some(o) if o.kind() == "identifier" && matches!(text_of(o, src), "self" | "cls") => Of::This,
                Some(o) if o.kind() == "identifier" => Of::Name(text_of(o, src).to_string()),
                // `super().save()` is the class's own, from what it extends.
                Some(o) if o.kind() == "call" && o.child_by_field_name("function").is_some_and(|f| text_of(f, src) == "super") => Of::This,
                Some(o) if o.kind() == "attribute" && text_of(o, src).chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') => {
                    Of::Dotted(text_of(o, src).to_string())
                }
                _ => Of::Unknown,
            };
            Ref::Member(text, of)
        }
        // The name of an argument is declared by what is called, which is not known here.
        "keyword_argument" if field == Some("name") => return None,
        _ => Ref::Name(text),
    };
    Some(Pointed { at: leaf.byte_range(), what })
}

fn go_ref(chain: &[Step], src: &str) -> Option<Pointed> {
    let (leaf, field) = *chain.last()?;
    let (parent, parent_field) = up(chain, 1)?;
    let text = text_of(leaf, src).to_string();
    let what = match (leaf.kind(), parent.kind()) {
        ("interpreted_string_literal_content" | "raw_string_literal_content", _) => {
            let imported = parent_field == Some("path") && up(chain, 2).is_some_and(|(spec, _)| spec.kind() == "import_spec");
            let (path, at) = unquoted(parent, src)?;
            return imported.then(|| Pointed { at, what: Ref::Module(path.to_string()) });
        }
        ("package_identifier", "import_spec") => Ref::Module(unquoted(parent.child_by_field_name("path")?, src)?.0.to_string()),
        ("field_identifier", "selector_expression") if field == Some("field") => {
            let of = parent.child_by_field_name("operand").filter(|o| o.kind() == "identifier").map_or(Of::Unknown, |o| Of::Name(text_of(o, src).to_string()));
            Ref::Member(text, of)
        }
        ("type_identifier", "qualified_type") if field == Some("name") => {
            Ref::Member(text, parent.child_by_field_name("package").map_or(Of::Unknown, |p| Of::Name(text_of(p, src).to_string())))
        }
        // `Store{Name: "x"}`: a field of the type being built.
        ("identifier", "literal_element") if parent_field == Some("key") => {
            let built = up(chain, 4).filter(|(node, _)| node.kind() == "composite_literal").and_then(|(node, _)| node.child_by_field_name("type"));
            match built.filter(|t| t.kind() == "type_identifier") {
                Some(of) => Ref::Member(text, Of::Type(text_of(of, src).to_string())),
                None => Ref::Name(text),
            }
        }
        ("identifier" | "type_identifier" | "package_identifier", _) => Ref::Name(text),
        _ => return None,
    };
    Some(Pointed { at: leaf.byte_range(), what })
}

/// A file read for a lookup.
struct Source {
    path: PathBuf,
    lang: Lang,
    text: String,
    outline: Outline,
}

/// Somewhere a name leads.
enum Hit {
    At(Rc<Source>, usize),
    /// A file as a whole.
    Top(PathBuf),
    Spot(Place),
}

fn place_in(path: &Path, text: &str, at: usize) -> Place {
    let before = text.get(..at).unwrap_or(text);
    let line = before.bytes().filter(|b| *b == b'\n').count() as u32;
    let column = before.rsplit('\n').next().map_or(0, |last| last.chars().count()) as u32;
    Place { path: path.to_path_buf(), line, column }
}

/// The name that starts at `at`.
fn word_at(text: &str, at: usize) -> &str {
    let rest = text.get(at..).unwrap_or("");
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
    &rest[..end]
}

fn rust_names(path: &str) -> Vec<String> {
    path.split("::").filter(|part| !part.is_empty()).map(str::to_string).collect()
}

struct Resolver<'a> {
    ask: &'a Ask<'a>,
    folders: &'a [PathBuf],
    cancel: &'a AtomicBool,
    deep: bool,
    loaded: HashMap<PathBuf, Option<Rc<Source>>>,
    searches: u8,
    steps: u32,
    /// The names being looked for in a file right now. Asked for again further down, a name is going round in
    /// a circle of files that pass it to each other, and none of them declares it.
    asking: Vec<(PathBuf, String)>,
}

impl Resolver<'_> {
    fn stopped(&mut self, depth: u8) -> bool {
        self.steps += 1;
        depth > MAX_DEPTH || self.steps > MAX_STEPS || self.cancel.load(Ordering::Relaxed)
    }

    /// A file, read once for this lookup. None for one that is too big, not source, or past what one lookup reads.
    fn source(&mut self, path: &Path) -> Option<Rc<Source>> {
        if let Some(known) = self.loaded.get(path) {
            return known.clone();
        }
        let mut read = None;
        if let Some(lang) = Lang::of(path).filter(|_| self.loaded.len() < MAX_FOLLOWED)
            && let Some(text) = self.ask.text_of(path)
            && let Some(tree) = outline::parse(lang, &text, self.cancel)
        {
            let outline = outline::outline(lang, &tree, &text, None);
            read = Some(Rc::new(Source { path: path.to_path_buf(), lang, text, outline }));
        }
        self.loaded.insert(path.to_path_buf(), read.clone());
        read
    }

    fn resolve(&mut self, src: &Rc<Source>, pointed: &Pointed) -> Vec<Hit> {
        let offset = pointed.at.start;
        match &pointed.what {
            Ref::Module(spec) => self.module(src, spec).into_iter().collect(),
            Ref::Name(name) => self.name(src, name, offset, 0),
            Ref::Member(name, of) => self.member(src, name, of, offset, 0),
            Ref::Path(names) => self.rust_path(src, names, offset, None, 0),
            Ref::From { module, name } => {
                let item = if name == "default" && src.lang.is_script() { Item::Default } else { Item::Named(name.clone()) };
                self.import(src, &Import { module: module.clone(), item, local: None, reexport: false }, None, 0)
            }
        }
    }

    /// The file an import path written in `src` names.
    fn module_file(&self, src: &Source, spec: &str) -> Option<PathBuf> {
        match src.lang {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => modules::script(&src.path, spec, self.folders),
            Lang::Python => modules::python(&src.path, spec, self.folders),
            Lang::Rust => modules::rust_child(&src.path, spec),
            Lang::Go => modules::go_package(&src.path, spec).and_then(|dir| modules::go_front(&dir)),
        }
    }

    fn module(&self, src: &Source, spec: &str) -> Option<Hit> {
        self.module_file(src, spec).map(Hit::Top)
    }

    /// What `name` stands for at `offset` of `src`.
    fn name(&mut self, src: &Rc<Source>, name: &str, offset: usize, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        if let Some(decl) = src.outline.visible(name, offset) {
            if let Kind::Import(index) = decl.kind
                && let Some(import) = src.outline.imports.get(index)
            {
                let found = self.import(src, import, Some(index), depth + 1);
                if !found.is_empty() {
                    return found;
                }
            }
            // An import that can't be followed (a package that isn't here) is still where the name comes from.
            return vec![Hit::At(src.clone(), decl.at.start)];
        }
        let found = self.implied(src, name, offset, depth);
        if found.is_empty() { self.search(src, name, false, None) } else { found }
    }

    /// A name with no declaration in its file: brought in with everything else of a module, or, in Go, declared
    /// in another file of the package.
    fn implied(&mut self, src: &Rc<Source>, name: &str, offset: usize, depth: u8) -> Vec<Hit> {
        let globs = src.outline.imports.iter().filter(|i| i.item == Item::Glob);
        match src.lang {
            Lang::Rust if name == "Self" => match src.outline.owner_at(offset).map(|o| o.name.clone()) {
                Some(owner) => self.name(src, &owner, offset, depth + 1),
                None => vec![],
            },
            Lang::Rust => {
                for import in globs {
                    let mut path = rust_names(&import.module);
                    path.push(name.to_string());
                    let found = self.rust_path(src, &path, 0, None, depth + 1);
                    if !found.is_empty() {
                        return found;
                    }
                }
                vec![]
            }
            Lang::Python => {
                for import in globs {
                    let found =
                        self.module_file(src, &import.module).map(|file| self.exported(&file, &Item::Named(name.to_string()), depth + 1)).unwrap_or_default();
                    if !found.is_empty() {
                        return found;
                    }
                }
                vec![]
            }
            Lang::Go => src.path.parent().map(|dir| self.go_package_item(dir, name, false, None)).unwrap_or_default(),
            _ => vec![],
        }
    }

    /// What a Go package declares as `name`, in any of its files: at the top, or (`member`) as a method or field
    /// of `owner`.
    fn go_package_item(&mut self, dir: &Path, name: &str, member: bool, owner: Option<&str>) -> Vec<Hit> {
        let mut found = vec![];
        for file in modules::go_files(dir) {
            let Some(source) = self.source(&file) else { continue };
            let decls = source.outline.decls.iter().filter(|d| d.name == name);
            let fits = decls.filter(|d| {
                if member {
                    d.kind == Kind::Member && owner.is_none_or(|o| d.owner.as_deref() == Some(o))
                } else {
                    d.top && !matches!(d.kind, Kind::Member | Kind::Import(_))
                }
            });
            found.extend(fits.map(|d| Hit::At(source.clone(), d.at.start)));
        }
        found
    }

    /// Where what an import names is declared. `own`: the import's place in `src`, so its path is not read as
    /// naming itself.
    fn import(&mut self, src: &Rc<Source>, import: &Import, own: Option<usize>, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        match src.lang {
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => {
                let Some(file) = self.module_file(src, &import.module) else { return vec![] };
                let found = self.exported(&file, &import.item, depth + 1);
                if !found.is_empty() {
                    return found;
                }
                // Not handed out at the top of the file: declared deeper in it (a package's types, in a `declare
                // namespace`), or not written there at all (JSON, a module built at run time). Then the file is
                // still the answer.
                let deeper = match (&import.item, self.source(&file)) {
                    (Item::Named(name), Some(source)) => {
                        let decls = source.outline.decls.iter().filter(|d| d.name == *name && !matches!(d.kind, Kind::Import(_)));
                        decls.min_by_key(|d| d.kind == Kind::Member).map(|d| Hit::At(source.clone(), d.at.start))
                    }
                    _ => None,
                };
                vec![deeper.unwrap_or(Hit::Top(file))]
            }
            Lang::Python => {
                let file = self.module_file(src, &import.module);
                let Item::Named(name) = &import.item else { return file.map(Hit::Top).into_iter().collect() };
                let inside = file.as_deref().map(|f| self.exported(f, &import.item, depth + 1)).unwrap_or_default();
                if !inside.is_empty() {
                    return inside;
                }
                // `from package import module`.
                let dot = if import.module.ends_with('.') { "" } else { "." };
                let module = self.module_file(src, &format!("{}{dot}{name}", import.module));
                module.or(file).map(Hit::Top).into_iter().collect()
            }
            Lang::Rust => {
                let mut path = rust_names(&import.module);
                if let Item::Named(name) = &import.item {
                    path.push(name.clone());
                }
                self.rust_path(src, &path, 0, own, depth + 1)
            }
            Lang::Go => self.module(src, &import.module).into_iter().collect(),
        }
    }

    /// Look for `name` in `file` with `look`, unless that is what is being done already further up.
    fn once(&mut self, file: &Path, name: String, look: impl FnOnce(&mut Self) -> Vec<Hit>) -> Vec<Hit> {
        let key = (file.to_path_buf(), name);
        if self.asking.contains(&key) {
            return vec![];
        }
        self.asking.push(key);
        let found = look(self);
        self.asking.pop();
        found
    }

    /// What the module in `file` hands out as `item`.
    fn exported(&mut self, file: &Path, item: &Item, depth: u8) -> Vec<Hit> {
        self.once(file, format!("{item:?}"), |this| this.handed_out(file, item, depth))
    }

    fn handed_out(&mut self, file: &Path, item: &Item, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        let Some(target) = self.source(file) else { return vec![] };
        // The end of the file is in no function, so a name looked up there is one of the file's own.
        let end = target.text.len();
        let name = match item {
            Item::Whole | Item::Glob => return vec![Hit::Top(file.to_path_buf())],
            Item::Default => match target.outline.default.clone() {
                Some(ExportTo::At(at)) => return vec![Hit::At(target.clone(), at)],
                Some(ExportTo::Local(name)) => return self.name(&target, &name, end, depth + 1),
                None => "default",
            },
            Item::Named(name) => name.as_str(),
        };
        if let Some(export) = target.outline.exports.iter().find(|e| e.name == name) {
            return match &export.to {
                ExportTo::At(at) => vec![Hit::At(target.clone(), *at)],
                ExportTo::Local(local) => self.name(&target, local, end, depth + 1),
            };
        }
        if let Some(decl) = target.outline.top(name).filter(|_| name != "default") {
            if let Kind::Import(index) = decl.kind
                && let Some(import) = target.outline.imports.get(index)
            {
                let found = self.import(&target, import, Some(index), depth + 1);
                if !found.is_empty() {
                    return found;
                }
            }
            return vec![Hit::At(target.clone(), decl.at.start)];
        }
        // Passed on from another module: `export { name } from`, `export * from`, Python's `from x import *`.
        for (index, import) in target.outline.imports.iter().enumerate() {
            let found = match &import.item {
                Item::Glob if import.reexport || target.lang == Lang::Python => match self.module_file(&target, &import.module) {
                    Some(from) => self.exported(&from, &Item::Named(name.to_string()), depth + 1),
                    None => vec![],
                },
                Item::Glob => vec![],
                _ if import.reexport && import.local.as_deref() == Some(name) => self.import(&target, import, Some(index), depth + 1),
                _ => vec![],
            };
            if !found.is_empty() {
                return found;
            }
        }
        vec![]
    }

    fn member(&mut self, src: &Rc<Source>, name: &str, of: &Of, offset: usize, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        let around = src.outline.owner_at(offset).map(|o| o.name.clone());
        // Some(…) once what it is a member of is known, also when that has no such member.
        let known = match of {
            Of::This => around.as_deref().map(|owner| self.owned(src, owner, name, depth + 1)).filter(|found| !found.is_empty()),
            Of::Type(owner) => Some(self.of_type(src, owner, name, offset, depth)),
            Of::Name(holder) => self.of_name(src, holder, name, offset, depth),
            Of::Dotted(module) => {
                let first = module.split('.').next().unwrap_or(module);
                let whole = src.outline.visible(first, offset).is_some_and(|d| matches!(d.kind, Kind::Import(_)));
                whole.then(|| self.module_file(src, module).map(|file| self.exported(&file, &Item::Named(name.to_string()), depth + 1)).unwrap_or_default())
            }
            Of::Unknown => None,
        };
        if let Some(found) = known {
            return found;
        }
        // What it is a member of can't be told without types: any member of that name, the ones of the class
        // around it first, then the rest of the file, then the project.
        let mut here: Vec<&outline::Decl> = src.outline.members(name).collect();
        here.sort_by_key(|d| d.owner != around);
        let mut found: Vec<Hit> = here.into_iter().map(|d| Hit::At(src.clone(), d.at.start)).collect();
        if found.is_empty() && src.lang == Lang::Go {
            found = src.path.parent().map(|dir| self.go_package_item(dir, name, true, None)).unwrap_or_default();
        }
        if found.is_empty() { self.search(src, name, true, None) } else { found }
    }

    /// `name` of what `holder` is at `offset`. None when `holder` is a value whose type would say, which Tern
    /// doesn't know.
    fn of_name(&mut self, src: &Rc<Source>, holder: &str, name: &str, offset: usize, depth: u8) -> Option<Vec<Hit>> {
        let Some(decl) = src.outline.visible(holder, offset) else {
            // Go's package-wide names are in its other files. Elsewhere a name declared nowhere in the file is the
            // language's own (`console`, `Math`), and no file of the project has it.
            let package = src.lang == Lang::Go && src.path.parent().is_some_and(|dir| !self.go_package_item(dir, holder, false, None).is_empty());
            return if package { None } else { Some(vec![]) };
        };
        match decl.kind {
            Kind::Import(index) => {
                let import = src.outline.imports.get(index)?;
                Some(match (&import.item, src.lang) {
                    (Item::Whole, Lang::Go) => {
                        modules::go_package(&src.path, &import.module).map(|dir| self.go_package_item(&dir, name, false, None)).unwrap_or_default()
                    }
                    (Item::Whole, Lang::JavaScript | Lang::TypeScript | Lang::Tsx | Lang::Python) => {
                        self.module_file(src, &import.module).map(|file| self.exported(&file, &Item::Named(name.to_string()), depth + 1)).unwrap_or_default()
                    }
                    // Something of another file: its member is written where it is.
                    _ => {
                        let holders = self.import(src, import, Some(index), depth + 1);
                        self.members_of(holders, name, depth)
                    }
                })
            }
            Kind::Type | Kind::Module => Some(self.owned(src, holder, name, depth + 1)),
            // An object written out with its methods, `const api = { get() {} }`. Any other value has a type that
            // would say, which is not known.
            Kind::Value | Kind::Function => Some(Self::written(src, holder, name)).filter(|found| !found.is_empty()),
            Kind::Member => None,
        }
    }

    /// `name` of the type called `owner` at `offset`.
    fn of_type(&mut self, src: &Rc<Source>, owner: &str, name: &str, offset: usize, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        let own = Self::written(src, owner, name);
        if !own.is_empty() {
            return own;
        }
        // Where the type is declared, its members are; only then is the project looked through.
        let holders = self.name(src, owner, offset, depth + 1);
        let found = self.members_of(holders, name, depth);
        if found.is_empty() { self.owned(src, owner, name, depth + 1) } else { found }
    }

    /// The members called `name` that `src` itself writes for `owner`.
    fn written(src: &Rc<Source>, owner: &str, name: &str) -> Vec<Hit> {
        src.outline.members(name).filter(|d| d.owner.as_deref() == Some(owner)).map(|d| Hit::At(src.clone(), d.at.start)).collect()
    }

    /// The member `name` of each thing found.
    fn members_of(&mut self, holders: Vec<Hit>, name: &str, depth: u8) -> Vec<Hit> {
        let mut found = vec![];
        for holder in holders {
            match holder {
                Hit::Top(file) => found.extend(self.exported(&file, &Item::Named(name.to_string()), depth + 1)),
                Hit::At(source, at) => {
                    let owner = word_at(&source.text, at).to_string();
                    found.extend(self.owned(&source, &owner, name, depth + 1));
                }
                Hit::Spot(_) => {}
            }
        }
        found
    }

    /// The member `name` of what `src` calls `owner`: written in it, in what it extends, or (Rust, Go) in
    /// another file that adds to it.
    fn owned(&mut self, src: &Rc<Source>, owner: &str, name: &str, depth: u8) -> Vec<Hit> {
        if self.stopped(depth) {
            return vec![];
        }
        let own = Self::written(src, owner, name);
        if !own.is_empty() {
            return own;
        }
        if src.lang == Lang::Go {
            let found = src.path.parent().map(|dir| self.go_package_item(dir, name, true, Some(owner))).unwrap_or_default();
            if !found.is_empty() {
                return found;
            }
        }
        let bases: Vec<(String, usize)> =
            src.outline.owners.iter().filter(|o| o.name == owner).flat_map(|o| o.bases.iter().map(|b| (b.clone(), o.body.start))).collect();
        for (base, at) in bases {
            let found = self.of_type(src, &base, name, at, depth + 1);
            if !found.is_empty() {
                return found;
            }
        }
        if matches!(src.lang, Lang::Rust | Lang::Go) { self.search(src, name, true, Some(owner)) } else { vec![] }
    }

    /// Where a Rust path leads from `offset` of `src`. `own`: the `use` being followed, whose first name is then
    /// not that `use` itself.
    fn rust_path(&mut self, src: &Rc<Source>, names: &[String], offset: usize, own: Option<usize>, depth: u8) -> Vec<Hit> {
        let Some(first) = names.first().filter(|_| !self.stopped(depth)) else { return vec![] };
        let follow = |import: &Import, rest: &[String]| {
            let mut path = rust_names(&import.module);
            if let Item::Named(name) = &import.item {
                path.push(name.clone());
            }
            path.extend_from_slice(rest);
            path
        };
        let (mut module, mut next) = match first.as_str() {
            "crate" => (modules::rust_root(&src.path), 1),
            "self" => (src.path.clone(), 1),
            "super" => {
                let (mut module, mut next) = (src.path.clone(), 0);
                while names.get(next).is_some_and(|n| n == "super") {
                    let Some(parent) = modules::rust_parent(&module) else { return vec![] };
                    (module, next) = (parent, next + 1);
                }
                (module, next)
            }
            "Self" => {
                let Some(owner) = src.outline.owner_at(offset).map(|o| o.name.clone()) else { return vec![] };
                let path: Vec<String> = std::iter::once(owner).chain(names[1..].iter().cloned()).collect();
                return self.rust_path(src, &path, offset, own, depth + 1);
            }
            _ => match src.outline.visible(first, offset).filter(|d| Some(d.kind) != own.map(Kind::Import)).map(|d| (d.kind, d.at.start)) {
                Some((Kind::Import(index), _)) => {
                    let Some(import) = src.outline.imports.get(index) else { return vec![] };
                    return self.rust_path(src, &follow(import, &names[1..]), 0, Some(index), depth + 1);
                }
                Some((Kind::Module, at)) => match modules::rust_child(&src.path, first) {
                    Some(file) => (file, 1),
                    // Written in this file, between braces: its items are among the file's.
                    None if names.len() == 1 => return vec![Hit::At(src.clone(), at)],
                    None => return self.rust_item(src, &names[1..], depth + 1),
                },
                Some((_, at)) if names.len() == 1 => return vec![Hit::At(src.clone(), at)],
                // `Shape::Circle`, `Point::new`: with no such member written (a derive made it), the type.
                Some((Kind::Type, at)) => {
                    let found = self.owned(src, first, &names[1], depth + 1);
                    return if found.is_empty() { vec![Hit::At(src.clone(), at)] } else { found };
                }
                Some(_) => return vec![],
                None => match modules::rust_crate(&src.path, first) {
                    Some(root) => (root, 1),
                    // Not a crate either: something a glob brought in (`use shapes::*`, then `Shape::new`).
                    None => {
                        let holders = self.implied(src, first, offset, depth + 1);
                        return if names.len() == 1 { holders } else { self.members_of(holders, &names[1], depth) };
                    }
                },
            },
        };
        loop {
            let Some(name) = names.get(next) else { return vec![Hit::Top(module)] };
            match modules::rust_child(&module, name) {
                Some(child) => (module, next) = (child, next + 1),
                None => {
                    let Some(source) = self.source(&module) else { return vec![] };
                    return self.rust_item(&source, &names[next..], depth + 1);
                }
            }
        }
    }

    /// The item a path names in a module's file: `names` from the module on.
    fn rust_item(&mut self, module: &Rc<Source>, names: &[String], depth: u8) -> Vec<Hit> {
        self.once(&module.path, names.join("::"), |this| this.rust_item_in(module, names, depth))
    }

    fn rust_item_in(&mut self, module: &Rc<Source>, names: &[String], depth: u8) -> Vec<Hit> {
        let Some(name) = names.first().filter(|_| !self.stopped(depth)) else { return vec![] };
        let Some(decl) = module.outline.top(name) else {
            // Passed on from another module: `pub use imp::*`.
            let globs: Vec<Vec<String>> = module.outline.imports.iter().filter(|i| i.item == Item::Glob).map(|i| rust_names(&i.module)).collect();
            for mut path in globs {
                path.extend_from_slice(names);
                let found = self.rust_path(module, &path, 0, None, depth + 1);
                if !found.is_empty() {
                    return found;
                }
            }
            return vec![];
        };
        let at = Hit::At(module.clone(), decl.at.start);
        match decl.kind {
            Kind::Import(index) => {
                let Some(import) = module.outline.imports.get(index) else { return vec![] };
                let mut path = rust_names(&import.module);
                if let Item::Named(name) = &import.item {
                    path.push(name.clone());
                }
                path.extend_from_slice(&names[1..]);
                self.rust_path(module, &path, 0, Some(index), depth + 1)
            }
            Kind::Module if names.len() > 1 => self.rust_item(module, &names[1..], depth + 1),
            Kind::Type if names.len() > 1 => {
                let found = self.owned(module, name, &names[1], depth + 1);
                if found.is_empty() { vec![at] } else { found }
            }
            _ => vec![at],
        }
    }

    /// Look through the project for a declaration of `name`: one at the top of a file, or (`members`) a member, of
    /// `owner` when that is given. Only when the lookup was asked for (`deep`), and nearest to `src` first.
    fn search(&mut self, src: &Rc<Source>, name: &str, members: bool, owner: Option<&str>) -> Vec<Hit> {
        if !self.deep || self.searches >= MAX_SEARCHES || self.cancel.load(Ordering::Relaxed) || name.chars().count() < 2 {
            return vec![];
        }
        self.searches += 1;
        // The project the file is in; for a file of none, its repository.
        let inside = self.folders.iter().filter(|f| src.path.starts_with(f)).min_by_key(|f| f.components().count());
        let Some(root) = inside.map(PathBuf::as_path).or_else(|| crate::paths::project_of(&src.path)) else { return vec![] };
        let found = Mutex::new(Vec::<Place>::new());
        let finder = memchr::memmem::Finder::new(name.as_bytes());
        let (cancel, lang, ask) = (self.cancel, src.lang, self.ask);
        let walk = ignore::WalkBuilder::new(root).hidden(false).require_git(false).filter_entry(|e| e.file_name() != ".git").build_parallel();
        walk.run(|| {
            let (found, finder, from) = (&found, &finder, &src.path);
            Box::new(move |entry| {
                let full = || found.lock().map_or(true, |f| f.len() >= MAX_FOUND);
                if cancel.load(Ordering::Relaxed) || full() {
                    return WalkState::Quit;
                }
                let Ok(entry) = entry else { return WalkState::Continue };
                let path = entry.path();
                let Some(file_lang) = Lang::of(path).filter(|l| lang.shares(*l) && path != from) else { return WalkState::Continue };
                let Some(text) = ask.text_of(path).filter(|text| declares(text.as_bytes(), finder, name.len())) else { return WalkState::Continue };
                let Some(tree) = outline::parse(file_lang, &text, cancel) else { return WalkState::Continue };
                let outline = outline::outline(file_lang, &tree, &text, Some(name));
                let fits = |d: &&outline::Decl| {
                    if members {
                        d.kind == Kind::Member && owner.is_none_or(|o| d.owner.as_deref() == Some(o))
                    } else {
                        d.top && !matches!(d.kind, Kind::Member | Kind::Import(_))
                    }
                };
                let places: Vec<Place> = outline.decls.iter().filter(fits).map(|d| place_in(path, &text, d.at.start)).collect();
                if let Ok(mut found) = found.lock() {
                    found.extend(places);
                }
                WalkState::Continue
            })
        });
        let mut places = found.into_inner().unwrap_or_default();
        // Nearest first: the fewest folders to leave and enter from the file, then by name, so the order is the
        // same each time.
        let here: Vec<_> = src.path.parent().map(|dir| dir.components().collect()).unwrap_or_default();
        let far = |place: &Place| {
            let there: Vec<_> = place.path.parent().map(|dir| dir.components().collect()).unwrap_or_default();
            let shared = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
            here.len() + there.len() - 2 * shared
        };
        places.sort_by(|a, b| far(a).cmp(&far(b)).then_with(|| a.path.cmp(&b.path)).then(a.line.cmp(&b.line)));
        places.into_iter().map(Hit::Spot).collect()
    }
}

/// Whether `name` is written somewhere in `text` the way a declaration writes it: first on its line, or after a
/// word that declares. Most files that only use a name are told apart by this, without being read closely.
fn declares(text: &[u8], finder: &memchr::memmem::Finder, len: usize) -> bool {
    const WORDS: [&[u8]; 34] = [
        b"function",
        b"function*",
        b"class",
        b"interface",
        b"type",
        b"enum",
        b"const",
        b"let",
        b"var",
        b"namespace",
        b"module",
        b"static",
        b"public",
        b"private",
        b"protected",
        b"readonly",
        b"get",
        b"set",
        b"async",
        b"abstract",
        b"override",
        b"declare",
        b"accessor",
        b"export",
        b"default",
        b"fn",
        b"struct",
        b"trait",
        b"mod",
        b"mut",
        b"union",
        b"pub",
        b"def",
        b"func",
    ];
    let in_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    finder.find_iter(text).any(|at| {
        if at.checked_sub(1).is_some_and(|i| in_name(text[i])) || text.get(at + len).is_some_and(|b| in_name(*b)) {
            return false;
        }
        let line = memchr::memrchr(b'\n', &text[..at]).map_or(0, |i| i + 1);
        let before = text[line..at].trim_ascii();
        let Some(last) = before.rsplit(|b| b.is_ascii_whitespace()).next().filter(|w| !w.is_empty()) else { return true };
        // `pub(crate) name`, Go's `func (s *Store) name`, Rust's `macro_rules! name`, Python's `self.name = …`, `*name()`,
        // and a member after another on its line: `{ get() {}, name() {} }`.
        WORDS.contains(&last) || last.last().is_some_and(|end| b")!{,;".contains(end)) || last == b"*" || before.ends_with(b"self.")
    })
}

/// Whether the character at byte `column` of a line could be part of a name, or of a path in quotes: only then is
/// a lookup worth starting.
pub fn worth_a_look(line: &str, column: usize) -> bool {
    let named = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let at = line.get(column..).and_then(|rest| rest.chars().next());
    let before = line.get(..column).and_then(|start| start.chars().next_back());
    if at.is_some_and(named) || before.is_some_and(named) {
        return true;
    }
    let quoted = |quote: char| line.get(..column).is_some_and(|start| start.matches(quote).count() % 2 == 1);
    at.is_some_and(|c| !c.is_whitespace()) && ['"', '\'', '`'].into_iter().any(quoted)
}

/// What is asked: where the name or import path at a place in a file leads.
pub struct Ask<'a> {
    /// The file, which says what language it is and where its imports start from.
    pub file: &'a Path,
    /// The place, in bytes of its text.
    pub offset: usize,
    /// The project's folders.
    pub folders: &'a [PathBuf],
    /// Look through the project for a name found nowhere near.
    pub deep: bool,
    /// The text of a file that is open with changes not saved yet, which is read in place of the one on disk.
    pub unsaved: &'a (dyn Fn(&Path) -> Option<String> + Sync),
}

impl Ask<'_> {
    /// A file's text: as it is open, else as it is on disk. None for one too big to be source, or not text.
    fn text_of(&self, path: &Path) -> Option<String> {
        (self.unsaved)(path).or_else(|| {
            let source = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_SOURCE as u64);
            source.then(|| std::fs::read_to_string(path).ok()).flatten()
        })
    }
}

/// Where the name or import path at `ask.offset` of `text`, the file's text as it is now, leads. Returns
/// `Found::Nothing` once `cancel` is set.
pub fn lookup(text: String, ask: &Ask, cancel: &AtomicBool) -> Found {
    let (file, offset, folders, deep) = (ask.file, ask.offset, ask.folders, ask.deep);
    let Some(lang) = Lang::of(file).filter(|_| text.len() <= MAX_SOURCE) else { return Found::Nothing };
    let Some(tree) = outline::parse(lang, &text, cancel) else { return Found::Nothing };
    let Some(pointed) = pointed_at(lang, &tree, &text, offset.min(text.len())) else { return Found::Nothing };
    let outline = outline::outline(lang, &tree, &text, None);
    drop(tree);
    // A name where it is declared leads nowhere. (`mod git;` declares too, but leads to its file.)
    if matches!(pointed.what, Ref::Name(_) | Ref::Member(..)) && outline.declares(&pointed.at) {
        return Found::Nothing;
    }
    let src = Rc::new(Source { path: file.to_path_buf(), lang, text, outline });
    let mut resolver = Resolver { ask, folders, cancel, deep, loaded: HashMap::new(), searches: 0, steps: 0, asking: vec![] };
    resolver.loaded.insert(src.path.clone(), Some(src.clone()));
    let hits = resolver.resolve(&src, &pointed);
    if cancel.load(Ordering::Relaxed) {
        return Found::Nothing;
    }
    let mut places: Vec<Place> = vec![];
    for hit in hits {
        let place = match hit {
            // The name itself, where an import that leads nowhere is written.
            Hit::At(source, at) if source.path == src.path && pointed.at.contains(&at) => continue,
            Hit::At(source, at) => place_in(&source.path, &source.text, at),
            Hit::Top(path) => Place { path, line: 0, column: 0 },
            Hit::Spot(place) => place,
        };
        if !places.contains(&place) {
            places.push(place);
        }
    }
    let (name, file) = match pointed.what {
        Ref::Module(spec) => (spec, true),
        Ref::Name(name) | Ref::Member(name, _) | Ref::From { name, .. } => (name, false),
        Ref::Path(names) => (names.join("::"), false),
    };
    if places.is_empty() {
        return Found::Missing { origin: pointed.at, name, file };
    }
    let place = places.remove(0);
    Found::Place { origin: pointed.at, name, place, others: places.len() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A project on disk: each `(path, text)` is a file of it.
    struct Project(PathBuf);

    impl Project {
        fn new(files: &[(&str, &str)]) -> Project {
            let dir = std::env::temp_dir().join(format!("tern-definition-{}-{}", std::process::id(), crate::store::new_id()));
            for (path, text) in files {
                let path = dir.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Project(dir)
        }

        fn lookup(&self, file: &str, needle: &str, nth: usize, deep: bool) -> Found {
            let path = self.0.join(file);
            let text = fs::read_to_string(&path).unwrap();
            let offset = text.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("{needle:?} #{nth} is not in {file}")).0;
            ask(&path, text, offset, std::slice::from_ref(&self.0), deep)
        }

        /// Where the `nth` `needle` of `file` leads, as "file:line:column" counted from 1, with "+n" for other
        /// places, "?" for a name not found and "-" for nothing to follow.
        fn go(&self, file: &str, needle: &str, nth: usize) -> String {
            self.show(self.lookup(file, needle, nth, false))
        }

        /// As a click does: looking through the project too.
        fn click(&self, file: &str, needle: &str, nth: usize) -> String {
            self.show(self.lookup(file, needle, nth, true))
        }

        fn show(&self, found: Found) -> String {
            match found {
                Found::Nothing => "-".into(),
                Found::Missing { name, .. } => format!("?{name}"),
                Found::Place { place, others, .. } => {
                    let path = place.path.strip_prefix(&self.0).unwrap_or(&place.path).to_string_lossy().into_owned();
                    let more = if others > 0 { format!(" +{others}") } else { String::new() };
                    format!("{path}:{}:{}{more}", place.line + 1, place.column + 1)
                }
            }
        }
    }

    fn ask(file: &Path, text: String, offset: usize, folders: &[PathBuf], deep: bool) -> Found {
        lookup(text, &Ask { file, offset, folders, deep, unsaved: &|_| None }, &AtomicBool::new(false))
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_example_of_the_issue() {
        let p = Project::new(&[
            ("src/app.ts", "import { formatDate } from './utils/format'\nconst label = formatDate(date)\n\nfunction local() {}\nlocal()\n"),
            ("src/utils/format.ts", "const pad = (n: number) => n\n\nexport function formatDate(date: Date) {\n  return pad(1)\n}\n"),
        ]);
        assert_eq!(p.go("src/app.ts", "formatDate", 1), "src/utils/format.ts:3:17", "where it is called");
        assert_eq!(p.go("src/app.ts", "formatDate", 0), "src/utils/format.ts:3:17", "in the import list");
        assert_eq!(p.go("src/app.ts", "./utils/format", 0), "src/utils/format.ts:1:1", "the import path");
        assert_eq!(p.go("src/app.ts", "utils/format", 0), "src/utils/format.ts:1:1", "anywhere in the path");
        assert_eq!(p.go("src/app.ts", "local", 1), "src/app.ts:4:10", "a function of the same file");
        assert_eq!(p.go("src/app.ts", "local", 0), "-", "where it is declared leads nowhere");
        assert_eq!(p.go("src/app.ts", "const", 0), "-", "a keyword");
        assert_eq!(p.go("src/app.ts", "date", 0), "?date", "declared nowhere in sight");
        assert_eq!(p.click("src/app.ts", "date", 0), "?date");
        // The underline covers the name, or all of the path.
        let Found::Place { origin, name, .. } = p.lookup("src/app.ts", "utils/format", 0, false) else { panic!("the path leads to a file") };
        assert_eq!((origin, name.as_str()), (28..42, "./utils/format"));
        let Found::Place { origin, .. } = p.lookup("src/app.ts", "formatDate", 1, false) else { panic!("the call leads to the function") };
        assert_eq!(origin, 58..68);
    }

    #[test]
    fn a_name_at_the_end_of_the_pointer_is_still_the_name() {
        let p = Project::new(&[("a.js", "function run() {}\nrun();\n")]);
        let text = "function run() {}\nrun();\n".to_string();
        let end = text.rfind("run").unwrap() + 3;
        let found = ask(&p.0.join("a.js"), text, end, &[], false);
        assert_eq!(p.show(found), "a.js:1:10", "the caret is after the last letter");
    }

    #[test]
    fn script_imports_defaults_namespaces_and_what_is_passed_on() {
        let p = Project::new(&[
            (
                "src/main.tsx",
                "import App, { helper as help, Kind } from './app';\nimport * as tools from './tools';\nimport data from './data.json';\nimport { missing } from 'no-such-package';\nimport { deep } from './barrel';\nimport def from './barrel';\nexport { other } from './tools';\nconst el = <App kind={Kind.Big} />;\nhelp(); tools.run(); tools.nothing(); data; missing(); deep(); def(); console.log(1);\nlet k: Kind; let t: tools.Options;\n",
            ),
            ("src/app.tsx", "export default function App() { return null }\nexport function helper() {}\nexport enum Kind { Big, Small }\n"),
            ("src/tools.ts", "export const run = () => {};\nexport function other() {}\nexport interface Options { a: number }\n"),
            ("src/data.json", "{}"),
            ("src/barrel.ts", "export * from './inner/deep';\nexport { default } from './inner/def';\n"),
            ("src/inner/deep.ts", "export { deepImpl as deep };\nfunction deepImpl() {}\n"),
            ("src/inner/def.ts", "const value = () => 1;\nexport default value;\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("src/main.tsx", needle, nth);
        assert_eq!(go("App", 0), "src/app.tsx:1:25", "the default import");
        assert_eq!(go("App kind", 0), "src/app.tsx:1:25", "as a tag");
        assert_eq!(go("<App", 0), "-", "the bracket before it is not the name");
        assert_eq!(go("helper", 0), "src/app.tsx:2:17", "the name it has there");
        assert_eq!(go("help", 2), "src/app.tsx:2:17", "the name it has here");
        assert_eq!(go("Kind.Big", 0), "src/app.tsx:3:13");
        assert_eq!(go("Big", 0), "src/app.tsx:3:20", "a member of what was imported");
        assert_eq!(go("tools.run", 0), "src/tools.ts:1:1", "a module taken whole");
        assert_eq!(go("run", 0), "src/tools.ts:1:14");
        assert_eq!(go("nothing", 0), "?nothing", "the module has no such name");
        assert_eq!(go("data;", 0), "src/data.json:1:1", "a file with no names in it");
        assert_eq!(go("missing()", 0), "src/main.tsx:4:10", "a package that isn't here: where it is imported");
        assert_eq!(go("missing", 0), "?missing", "and at the import itself, nowhere");
        assert_eq!(go("no-such-package", 0), "?no-such-package");
        assert_eq!(go("deep()", 0), "src/inner/deep.ts:2:10", "through export * and an export list");
        assert_eq!(go("def()", 0), "src/inner/def.ts:1:7", "through its export of default");
        assert_eq!(go("other", 0), "src/tools.ts:2:17", "in an export list with a source");
        assert_eq!(go("log", 0), "?log", "console is the language's own");
        assert_eq!(p.click("src/main.tsx", "log", 0), "?log", "and not looked for in the project");
        assert_eq!(go("Kind;", 0), "src/app.tsx:3:13", "as a type");
        assert_eq!(go("Options", 0), "src/tools.ts:3:18", "a type of a module taken whole");
    }

    #[test]
    fn a_package_leads_into_node_modules() {
        let p = Project::new(&[
            ("src/view.tsx", "import React, { useState } from 'react';\nimport { chunk } from 'tools';\nuseState(1); chunk([]);\n"),
            ("node_modules/react/package.json", "{ \"main\": \"index.js\", \"types\": \"index.d.ts\" }"),
            ("node_modules/react/index.js", "module.exports = {};\n"),
            ("node_modules/react/index.d.ts", "export = React;\ndeclare namespace React {\n    function useState<S>(initial: S): [S, (next: S) => void];\n}\n"),
            ("node_modules/tools/package.json", "{ \"main\": \"lib/index.js\" }"),
            ("node_modules/tools/lib/index.js", "exports.chunk = function (list) { return list; };\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("src/view.tsx", needle, nth);
        assert_eq!(go("'react'", 0), "-", "the quote is not the path");
        assert_eq!(go("react'", 0), "node_modules/react/index.d.ts:1:1", "the path: the package's types");
        assert_eq!(go("useState(1)", 0), "node_modules/react/index.d.ts:3:14", "a name declared deeper in them, in a namespace");
        assert_eq!(go("chunk([])", 0), "node_modules/tools/lib/index.js:1:9", "a name the package's code exports");
    }

    #[test]
    fn script_members_of_classes_and_objects() {
        let p = Project::new(&[
            (
                "shapes.ts",
                "import { Base } from './base';\nclass Shape extends Base {\n  size = 1;\n  area() { return this.size * this.scale() + this.width; }\n  static unit() { return new Shape(); }\n}\nconst api = { get() {}, post: () => {} };\nShape.unit(); api.post(); api.get();\nfunction use(s) { s.area(); s.missing(); }\n",
            ),
            ("base.ts", "export class Base {\n  width = 2;\n  scale() { return 1; }\n}\n"),
            ("far/away.ts", "export class Other { missing() {} }\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("shapes.ts", needle, nth);
        assert_eq!(go("size", 1), "shapes.ts:3:3", "this.size");
        assert_eq!(go("scale", 0), "base.ts:3:3", "from the class it extends, in another file");
        assert_eq!(go("width", 0), "base.ts:2:3");
        assert_eq!(go("unit", 1), "shapes.ts:5:10", "of the class by its name");
        assert_eq!(go("post", 1), "shapes.ts:7:25", "of an object kept in a variable");
        assert_eq!(go("get", 1), "shapes.ts:7:15");
        assert_eq!(go("area", 1), "shapes.ts:4:3", "of something of no known type: the one this file has");
        assert_eq!(go("missing", 0), "?missing", "none in this file");
        assert_eq!(p.click("shapes.ts", "missing", 0), "far/away.ts:1:22", "a click looks through the project");
    }

    #[test]
    fn commonjs_modules() {
        let p = Project::new(&[
            (
                "index.js",
                "const lib = require('./lib');\nconst { join, twice: double } = require('./lib');\nlib.join(); join(); double(); lib.three();\nconst whole = require('./whole');\nwhole();\n",
            ),
            ("lib.js", "function join() {}\nconst twice = (n) => n * 2;\nmodule.exports = { join, twice, three() {} };\n"),
            ("whole.js", "function run() {}\nmodule.exports = run;\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("index.js", needle, nth);
        assert_eq!(go("./lib", 0), "lib.js:1:1");
        assert_eq!(go("lib.join", 0), "lib.js:1:1");
        assert_eq!(go("join", 1), "lib.js:1:10", "lib.join");
        assert_eq!(go("join()", 1), "lib.js:1:10", "taken apart from require");
        assert_eq!(go("double", 1), "lib.js:2:7", "under another name");
        assert_eq!(go("three", 0), "lib.js:3:33", "written in the exports themselves");
        assert_eq!(go("whole()", 0), "whole.js:1:10", "module.exports as a whole");
    }

    #[test]
    fn rust_paths_modules_and_members() {
        let p = Project::new(&[
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            (
                "src/main.rs",
                "mod git;\nmod shapes;\nmod inline { pub fn within() {} }\nuse crate::git::{self, status, DiffBase as Base};\nuse shapes::*;\n\nfn main() {\n    let base = Base::Staged;\n    status(base);\n    git::status(Base::All);\n    crate::git::deep::dive();\n    let s = Shape::new(1);\n    s.area();\n    inline::within();\n    helper!(status(base), s.area(), crate::git::status);\n    let p = Point { x: 1 };\n    let Point { x: px } = p;\n    Vec::new();\n}\n\nmacro_rules! helper { ($($t:tt)*) => {} }\nstruct Point { x: i32 }\n",
            ),
            ("src/git.rs", "pub mod deep;\npub enum DiffBase { Staged, All }\npub fn status(base: DiffBase) {}\n"),
            ("src/git/deep.rs", "pub fn dive() { super::status(super::DiffBase::All); }\n"),
            ("src/shapes.rs", "pub use self::imp::Shape;\nmod imp;\n"),
            (
                "src/shapes/imp.rs",
                "pub struct Shape { side: f32 }\nimpl Shape {\n    pub fn new(side: i32) -> Self { Self::make() }\n    fn make() -> Self { Shape { side: 0. } }\n    pub fn area(&self) -> f32 { self.side * self.side }\n}\n",
            ),
        ]);
        let go = |needle: &str, nth: usize| p.go("src/main.rs", needle, nth);
        assert_eq!(go("git;", 0), "src/git.rs:1:1", "mod git;");
        assert_eq!(go("inline", 0), "-", "a module written here is declared here");
        assert_eq!(go("crate::git", 0), "src/main.rs:1:1", "crate");
        assert_eq!(go("git::{", 0), "src/git.rs:1:1", "a module in a use");
        assert_eq!(go("status", 0), "src/git.rs:3:8", "a function in a use list");
        assert_eq!(go("DiffBase", 0), "src/git.rs:2:10");
        assert_eq!(go("Base}", 0), "src/git.rs:2:10", "the name it is given");
        assert_eq!(go("Base::Staged", 0), "src/git.rs:2:10", "used under that name");
        assert_eq!(go("Staged", 0), "src/git.rs:2:21", "a variant through it");
        assert_eq!(go("status(base)", 0), "src/git.rs:3:8");
        assert_eq!(go("base)", 0), "src/main.rs:8:9", "a local");
        assert_eq!(go("git::status", 0), "src/git.rs:1:1", "the module by the name `self` gave it");
        assert_eq!(go("status(Base", 0), "src/git.rs:3:8");
        assert_eq!(go("deep", 0), "src/git/deep.rs:1:1");
        assert_eq!(go("dive", 0), "src/git/deep.rs:1:8");
        assert_eq!(go("Shape::new", 0), "src/shapes/imp.rs:1:12", "through a glob and a pub use");
        assert_eq!(go("new(1)", 0), "src/shapes/imp.rs:3:12", "an associated function");
        assert_eq!(go("area", 0), "?area", "a method of a value: no such member in this file");
        assert_eq!(p.click("src/main.rs", "area", 0), "src/shapes/imp.rs:5:12", "a click finds the only one in the project");
        assert_eq!(go("within", 1), "src/main.rs:3:21");
        assert_eq!(go("helper!", 0), "src/main.rs:21:14", "a macro");
        assert_eq!(go("status(base), s", 0), "src/git.rs:3:8", "inside a macro's brackets");
        assert_eq!(go("base), s", 0), "src/main.rs:8:9");
        assert_eq!(go("status);", 0), "src/git.rs:3:8", "a path inside them");
        assert_eq!(go("x: 1", 0), "src/main.rs:22:16", "a field where the struct is built");
        assert_eq!(go("x: px", 0), "src/main.rs:22:16", "and where it is taken apart");
        assert_eq!(go("Vec", 0), "?Vec", "the standard library is not looked in");
        let go = |file: &str, needle: &str, nth: usize| p.go(file, needle, nth);
        assert_eq!(go("src/git/deep.rs", "status", 0), "src/git.rs:3:8", "super");
        assert_eq!(go("src/git/deep.rs", "All", 0), "src/git.rs:2:29");
        assert_eq!(go("src/shapes/imp.rs", "make()", 0), "src/shapes/imp.rs:4:8", "Self::");
        assert_eq!(go("src/shapes/imp.rs", "Self {", 0), "src/shapes/imp.rs:1:12", "Self");
        assert_eq!(go("src/shapes/imp.rs", "side *", 0), "src/shapes/imp.rs:1:20", "self.field");
        assert_eq!(go("src/shapes.rs", "imp::Shape", 0), "src/shapes/imp.rs:1:1");
    }

    #[test]
    fn python_imports_and_members() {
        let p = Project::new(&[
            (
                "app/main.py",
                "import os\nimport app.models.user as users\nfrom . import helpers\nfrom .models import User, make\nfrom .models.user import *\nfrom .helpers import shout as loud\n\nclass Admin(User):\n    level = 1\n    def promote(self):\n        self.level += 1\n        self.rename('x')\n        return self.name\n\ndef run(count):\n    admin = Admin()\n    admin.promote()\n    helpers.shout(count)\n    loud(); make(); users.User; hidden(); os.getcwd()\n",
            ),
            ("app/__init__.py", ""),
            ("app/helpers.py", "def shout(text):\n    return text.upper()\n"),
            ("app/models/__init__.py", "from .user import User\nfrom .factory import *\n"),
            (
                "app/models/user.py",
                "class User:\n    def __init__(self):\n        self.name = ''\n    def rename(self, name):\n        self.name = name\n\ndef hidden():\n    pass\n",
            ),
            ("app/models/factory.py", "def make():\n    return 1\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("app/main.py", needle, nth);
        assert_eq!(go("app.models.user", 0), "app/__init__.py:1:1", "each part of a dotted import is a module");
        assert_eq!(go("models.user as", 0), "app/models/__init__.py:1:1");
        assert_eq!(go("user as", 0), "app/models/user.py:1:1");
        assert_eq!(go("helpers", 0), "app/helpers.py:1:1", "from . import a module");
        assert_eq!(go("models import", 0), "app/models/__init__.py:1:1");
        assert_eq!(go("User,", 0), "app/models/user.py:1:7", "through the package's own import");
        assert_eq!(go("make", 0), "app/models/factory.py:1:5", "through its import *");
        assert_eq!(go("shout as", 0), "app/helpers.py:1:5");
        assert_eq!(go("User)", 0), "app/models/user.py:1:7");
        assert_eq!(go("level +=", 0), "app/main.py:9:5", "self.attribute of the class");
        assert_eq!(go("rename", 0), "app/models/user.py:4:9", "self.method from the class it extends");
        assert_eq!(go("name\n\ndef", 0), "app/models/user.py:3:14", "an attribute set in its __init__");
        assert_eq!(go("Admin()", 0), "app/main.py:8:7");
        assert_eq!(go("promote()", 0), "app/main.py:10:9", "of a value: the one this file has");
        assert_eq!(go("shout(count)", 0), "app/helpers.py:1:5", "of a module");
        assert_eq!(go("count)", 1), "app/main.py:15:9", "a parameter");
        assert_eq!(go("loud()", 0), "app/helpers.py:1:5", "under the name it was given");
        assert_eq!(go("make()", 0), "app/models/factory.py:1:5");
        assert_eq!(go("User;", 0), "app/models/user.py:1:7", "of a module under another name");
        assert_eq!(go("hidden", 0), "app/models/user.py:7:5", "through this file's import *");
        assert_eq!(go("getcwd", 0), "?getcwd", "Python's own library");
        assert_eq!(go("os.getcwd", 0), "app/main.py:1:8", "where it is imported");
    }

    #[test]
    fn go_packages_and_methods() {
        let p = Project::new(&[
            ("go.mod", "module example.com/shop\n"),
            (
                "main.go",
                "package main\n\nimport (\n\t\"fmt\"\n\tst \"example.com/shop/store\"\n)\n\nfunc main() {\n\ts := st.New(\"a\")\n\ts.Get(\"k\")\n\tvar r st.Reader\n\thelper(limit)\n\tcfg := Config{Port: 1}\n\tcfg.Addr()\n\tfmt.Println(r)\n}\n",
            ),
            ("extra.go", "package main\n\nconst limit = 3\n\nfunc helper(n int) {}\n\ntype Config struct {\n\tPort int\n}\n"),
            ("config.go", "package main\n\nfunc (c Config) Addr() string { return \"\" }\n"),
            (
                "store/store.go",
                "package store\n\ntype Store struct{ name string }\n\ntype Reader interface{ Read() }\n\nfunc New(name string) *Store { return &Store{name: name} }\n",
            ),
            ("store/get.go", "package store\n\nfunc (s *Store) Get(key string) int { return len(s.name) }\n"),
        ]);
        let go = |needle: &str, nth: usize| p.go("main.go", needle, nth);
        assert_eq!(go("example.com/shop/store", 0), "store/store.go:1:1", "the import path: the file named after the package");
        assert_eq!(go("st \"", 0), "store/store.go:1:1", "the name given to it");
        assert_eq!(go("st.New", 0), "store/store.go:1:1");
        assert_eq!(go("New", 0), "store/store.go:7:6", "a function of the package");
        assert_eq!(go("Reader", 0), "store/store.go:5:6", "a type of the package");
        assert_eq!(go("helper", 0), "extra.go:5:6", "in another file of this package");
        assert_eq!(go("limit", 0), "extra.go:3:7");
        assert_eq!(go("Config{", 0), "extra.go:7:6");
        assert_eq!(go("Port", 0), "extra.go:8:2", "a field where the struct is built");
        assert_eq!(go("Addr", 0), "config.go:3:17", "a method written in another file of the package");
        assert_eq!(go("Get", 0), "?Get", "a method of a value from another package");
        assert_eq!(p.click("main.go", "Get", 0), "store/get.go:3:17");
        assert_eq!(p.go("store/get.go", "name", 0), "store/store.go:3:20", "a field, through the package");
    }

    #[test]
    fn a_click_looks_through_the_project_nearest_first() {
        let p = Project::new(&[
            (".gitignore", "build/\n"),
            ("web/src/page.ts", "render(); setup(); const w: Widget = null; plain.draw();\nfunction plain() {}\n"),
            ("web/src/near.ts", "export function render() {}\n"),
            ("web/lib/far.ts", "export function render() {}\nexport class Widget { draw() {} }\n"),
            ("api/render.ts", "export function render() {}\nconst other = { setup: 1 };\nsetup();\n"),
            ("api/setup.js", "export const setup = () => {};\n"),
            ("build/out.ts", "export function render() {}\nexport function setup() {}\n"),
            ("notes/render.md", "function render() {}\n"),
        ]);
        assert_eq!(p.go("web/src/page.ts", "render", 0), "?render", "not while the pointer only moves");
        assert_eq!(p.click("web/src/page.ts", "render", 0), "web/src/near.ts:1:17 +2", "the one beside the file, and how many more");
        assert_eq!(p.click("web/src/page.ts", "setup", 0), "api/setup.js:1:14", "JavaScript for TypeScript; ignored folders and uses are left out");
        assert_eq!(p.click("web/src/page.ts", "Widget", 0), "web/lib/far.ts:2:14");
        assert_eq!(p.go("web/src/page.ts", "draw", 0), "?draw", "a member of something of no known type, and no such member in this file");
        assert_eq!(p.click("web/src/page.ts", "draw", 0), "web/lib/far.ts:2:23", "the only one in the project");
        // Stopped before it starts.
        let path = p.0.join("web/src/page.ts");
        let stopped = Ask { file: &path, offset: 0, folders: std::slice::from_ref(&p.0), deep: true, unsaved: &|_| None };
        assert_eq!(lookup(fs::read_to_string(&path).unwrap(), &stopped, &AtomicBool::new(true)), Found::Nothing);
    }

    #[test]
    fn files_that_import_each_other_end() {
        let p = Project::new(&[
            ("a.ts", "export * from './b';\nimport { ghost } from './b';\nghost();\n"),
            ("b.ts", "export * from './a';\nexport { ghost } from './a';\n"),
            ("src/lib.rs", "mod a;\nuse a::*;\nfn f() { ghost(); }\n"),
            ("src/a.rs", "pub use super::*;\npub use crate::a::ghost;\n"),
            ("m.py", "from n import *\nghost()\n"),
            ("n.py", "from m import *\n"),
        ]);
        assert_eq!(p.go("a.ts", "ghost()", 0), "b.ts:1:1", "the module is there, the name is not");
        assert_eq!(p.go("src/lib.rs", "ghost", 0), "?ghost");
        assert_eq!(p.go("m.py", "ghost", 0), "?ghost");
    }

    #[test]
    fn a_file_open_with_unsaved_changes_is_read_as_it_is_open() {
        let p = Project::new(&[("a.ts", "import { run } from './b';\nrun(); later();\n"), ("b.ts", "export function run() {}\n")]);
        let (a, b) = (p.0.join("a.ts"), p.0.join("b.ts"));
        let text = fs::read_to_string(&a).unwrap();
        // Three lines were typed above it, and a function added, in the tab that has b.ts.
        let open = |path: &Path| (path == b).then(|| "\n\n\nexport function run() {}\nexport function later() {}\n".to_string());
        let folders = [p.0.clone()];
        let at = |needle: &str, deep: bool| {
            let ask = Ask { file: &a, offset: text.find(needle).unwrap(), folders: &folders, deep, unsaved: &open };
            p.show(lookup(text.clone(), &ask, &AtomicBool::new(false)))
        };
        assert_eq!(at("run()", false), "b.ts:4:17", "where it is in the tab, not on disk");
        assert_eq!(at("later", true), "b.ts:5:17", "also when the project is looked through");
    }

    #[test]
    fn files_that_each_pass_on_many_others_end_soon() {
        // Twelve files, each passing on everything from all the others: far more ways to follow a name than steps.
        let names: Vec<String> = (0..12).map(|i| format!("m{i}.ts")).collect();
        let text = |own: usize| (0..12).filter(|i| *i != own).map(|i| format!("export * from './m{i}';\n")).collect::<String>();
        let mut files: Vec<(String, String)> = names.iter().enumerate().map(|(i, name)| (name.clone(), text(i))).collect();
        files.push(("main.ts".into(), "import { ghost } from './m0';\nghost();\n".into()));
        let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
        let p = Project::new(&files);
        let started = std::time::Instant::now();
        assert_eq!(p.go("main.ts", "ghost()", 0), "m0.ts:1:1", "the module is there, the name in none of them");
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn only_source_files_of_a_known_language_are_looked_in() {
        let none = |name: &str, text: &str| ask(Path::new(name), text.to_string(), 2, &[], true);
        assert_eq!(none("notes.md", "see formatDate"), Found::Nothing);
        assert_eq!(none("Untitled-1", "function a() {}"), Found::Nothing);
        assert_eq!(none("data.json", "{\"a\": 1}"), Found::Nothing);
        assert_eq!(none("empty.ts", ""), Found::Nothing);
        // Past the end of the text.
        assert_eq!(ask(Path::new("a.ts"), "let a".to_string(), 500, &[], true), Found::Nothing);
    }

    #[test]
    fn what_is_worth_looking_up() {
        let line = "  import { formatDate } from './utils/format' // done";
        for (needle, worth) in
            [("import", true), ("formatDate", true), ("{", false), ("./utils", true), ("/format", true), ("  import", false), ("// done", false)]
        {
            assert_eq!(worth_a_look(line, line.find(needle).unwrap()), worth, "{needle:?}");
        }
        assert!(worth_a_look("x = formatDate", 14), "at the end of the line, after a name");
        assert!(!worth_a_look("", 0) && !worth_a_look("a", 9));
    }

    #[test]
    fn declarations_are_told_from_uses_before_a_file_is_read_closely() {
        let seen = |text: &str| declares(text.as_bytes(), &memchr::memmem::Finder::new(b"save"), 4);
        for text in [
            "function save() {}",
            "export async function save() {}",
            "  save() {",
            "  private save = () => {}",
            "pub(crate) fn save() {}",
            "fn save() {}",
            "def save(self):",
            "func (s *Store) save() {}",
            "    self.save = 1",
            "  *save() {}",
            "macro_rules! save {",
        ] {
            assert!(seen(text), "{text}");
        }
        assert!(seen("class Store { load() {}, save() {} }"), "after another member on its line");
        for text in ["store.save();", "if (ok) { x.save() }", "autosave()", "saved = true", "await store.save(1)", "return save_all()", "run(a, b.save)"] {
            assert!(!seen(text), "{text}");
        }
    }

    /// Timing on a real project: TERN_DEFINITION_FILE=…/src/app.ts TERN_DEFINITION_NAME=render cargo test --release
    /// definition::tests::timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn timing() {
        let file = PathBuf::from(std::env::var("TERN_DEFINITION_FILE").expect("TERN_DEFINITION_FILE"));
        let name = std::env::var("TERN_DEFINITION_NAME").expect("TERN_DEFINITION_NAME");
        let text = fs::read_to_string(&file).unwrap();
        let folder = crate::paths::project_of(&file).unwrap().to_path_buf();
        for (at, _) in text.match_indices(&name).take(3) {
            for deep in [false, true] {
                let t = std::time::Instant::now();
                let found = ask(&file, text.clone(), at, std::slice::from_ref(&folder), deep);
                println!("{name} at {at}, deep {deep}: {:?} in {:?}", found, t.elapsed());
            }
        }
    }
}
