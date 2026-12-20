//! Where an import leads: the file a module is in, by each language's own rules. The disk is asked only when a
//! lookup needs an answer; nothing is listed or kept beforehand.

use std::path::{Component, Path, PathBuf};

/// The most folders gone up from a file to find what its project is set up with (tsconfig.json, node_modules,
/// Cargo.toml, go.mod).
const UP: usize = 40;
/// A set-up file bigger than this is not one Tern reads.
const MAX_CONFIG: u64 = 1 << 20;
/// The endings a JavaScript or TypeScript module may be written without, in the order they are tried.
const SCRIPT: [&str; 9] = ["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "mts", "cts"];

/// A path without `.` and `..`, as it is written rather than as the disk has it: a link stays a link.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn read(path: &Path) -> Option<String> {
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_CONFIG);
    small.then(|| std::fs::read_to_string(path).ok()).flatten()
}

/// The folders from the one `file` is in up to its project's (one of `folders`), or `UP` of them for a file outside.
fn upward<'a>(file: &'a Path, folders: &'a [PathBuf]) -> impl Iterator<Item = &'a Path> {
    let top = folders.iter().filter(|f| file.starts_with(f)).max_by_key(|f| f.components().count());
    let mut done = false;
    file.ancestors().skip(1).take(UP).take_while(move |dir| {
        let go = !done;
        done = top.is_some_and(|top| top.as_path() == *dir);
        go
    })
}

// ---------- JavaScript and TypeScript ----------

/// The file `spec` names in an import written in `from`: a path beside it, an alias from tsconfig.json or
/// jsconfig.json, or a package in node_modules.
pub fn script(from: &Path, spec: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    let dir = from.parent()?;
    // Vite's `./logo.svg?raw` names the file before the question mark.
    let spec = spec.split(['?', '#']).next().filter(|s| !s.is_empty())?;
    if spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../") {
        return script_file(&tidy(&dir.join(spec)));
    }
    if spec.starts_with('/') {
        return script_file(Path::new(spec));
    }
    for above in upward(from, folders) {
        for name in ["tsconfig.json", "jsconfig.json"] {
            if let Some(found) = aliased(&above.join(name), spec, 0) {
                return Some(found);
            }
        }
    }
    package(dir, spec)
}

/// `base` as a module: the file itself, with an ending added, or a folder's index file.
fn script_file(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    let name = base.file_name()?.to_str()?;
    // TypeScript is imported under the name its build gives it: `./format.js` is `format.ts`.
    for (written, real) in [(".js", &[".ts", ".tsx", ".d.ts"][..]), (".jsx", &[".tsx"]), (".mjs", &[".mts", ".d.mts"]), (".cjs", &[".cts", ".d.cts"])] {
        if let Some(stem) = name.strip_suffix(written) {
            let found = real.iter().map(|ext| base.with_file_name(format!("{stem}{ext}"))).find(|p| p.is_file());
            if found.is_some() {
                return found;
            }
        }
    }
    let with_ending = SCRIPT.iter().chain(&["json", "vue", "svelte"]).map(|ext| base.with_file_name(format!("{name}.{ext}"))).find(|p| p.is_file());
    with_ending.or_else(|| base.is_dir().then(|| SCRIPT.iter().map(|ext| base.join(format!("index.{ext}"))).find(|p| p.is_file())).flatten())
}

/// JSON as tsconfig.json is written, with comments and commas before a closing bracket.
fn relaxed_json(text: &str) -> Option<serde_json::Value> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut star = false;
                for skipped in chars.by_ref() {
                    if star && skipped == '/' {
                        break;
                    }
                    star = skipped == '*';
                }
            }
            ('}' | ']', _) => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out).ok()
}

/// `spec` through the `paths` and `baseUrl` of a tsconfig.json, and of the files it extends.
fn aliased(config: &Path, spec: &str, depth: usize) -> Option<PathBuf> {
    let json = relaxed_json(&read(config)?)?;
    let dir = config.parent()?;
    let options = &json["compilerOptions"];
    let base = options["baseUrl"].as_str().map(|b| tidy(&dir.join(b)));
    let home = base.clone().unwrap_or_else(|| dir.to_path_buf());
    // Of the patterns that fit, the one with the longest fixed start wins, as TypeScript picks.
    let mut fits: Vec<(usize, &str, &serde_json::Value)> = vec![];
    for (pattern, targets) in options["paths"].as_object().into_iter().flatten() {
        match pattern.split_once('*') {
            Some((start, end)) if spec.len() >= start.len() + end.len() && spec.starts_with(start) && spec.ends_with(end) => {
                fits.push((start.len(), &spec[start.len()..spec.len() - end.len()], targets));
            }
            None if pattern == spec => fits.push((usize::MAX, "", targets)),
            _ => {}
        }
    }
    fits.sort_by_key(|fit| std::cmp::Reverse(fit.0));
    for (_, star, targets) in fits {
        for target in targets.as_array().into_iter().flatten().filter_map(|t| t.as_str()) {
            if let Some(found) = script_file(&tidy(&home.join(target.replace('*', star)))) {
                return Some(found);
            }
        }
    }
    if let Some(found) = base.and_then(|base| script_file(&tidy(&base.join(spec)))) {
        return Some(found);
    }
    if depth >= 4 {
        return None;
    }
    let extends = &json["extends"];
    let parents = extends.as_str().into_iter().chain(extends.as_array().into_iter().flatten().filter_map(|e| e.as_str()));
    for parent in parents.filter(|p| p.starts_with('.')) {
        let parent = tidy(&dir.join(parent));
        let parent = if parent.extension().is_some() { parent } else { parent.with_extension("json") };
        if let Some(found) = aliased(&parent, spec, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// A package in the nearest node_modules: its sources if it is one of this project's own, else what it says its
/// types or main file are.
fn package(dir: &Path, spec: &str) -> Option<PathBuf> {
    let mut parts = spec.splitn(if spec.starts_with('@') { 3 } else { 2 }, '/');
    let name = if spec.starts_with('@') { format!("{}/{}", parts.next()?, parts.next()?) } else { parts.next()?.to_string() };
    let rest = parts.next().unwrap_or("");
    for above in dir.ancestors().take(UP) {
        let modules = above.join("node_modules");
        let home = modules.join(&name);
        if !home.is_dir() {
            continue;
        }
        // A package of this project is a link to its folder: go there, so the file opened is the one worked on.
        let home = match std::fs::read_link(&home) {
            Ok(to) if to.is_absolute() => to,
            Ok(to) => tidy(&home.parent()?.join(to)),
            Err(_) => home,
        };
        if !rest.is_empty() {
            return script_file(&home.join(rest)).or_else(|| script_file(&home.join("src").join(rest)));
        }
        let types = modules.join("@types").join(name.trim_start_matches('@').replace('/', "__")).join("index.d.ts");
        return package_entry(&home).or_else(|| types.is_file().then_some(types));
    }
    None
}

fn package_entry(home: &Path) -> Option<PathBuf> {
    let json: serde_json::Value = read(&home.join("package.json")).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let own = ["src/index.ts", "src/index.tsx"].map(|p| home.join(p));
    let root = &json["exports"]["."];
    let named = [&json["source"], &json["types"], &json["typings"], &root["types"], &json["module"], &root["import"], &json["main"], &root["default"], root];
    let entries = named.into_iter().filter_map(|v| v.as_str()).map(|p| tidy(&home.join(p)));
    let source = json["source"].as_str().map(|p| tidy(&home.join(p)));
    source.into_iter().chain(own).chain(entries).find_map(|p| script_file(&p)).or_else(|| script_file(&home.join("index")))
}

// ---------- Python ----------

/// The file of the module `spec` (`pkg.mod`, `.sibling`, `..`) names in `from`.
pub fn python(from: &Path, spec: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    let name = spec.trim_start_matches('.');
    let dots = spec.len() - name.len();
    if dots > 0 {
        // One dot is the folder the file is in; each more is one folder up.
        return python_file(from.ancestors().nth(dots)?, name);
    }
    python_roots(from, folders).iter().find_map(|root| python_file(root, name))
}

fn python_file(base: &Path, dotted: &str) -> Option<PathBuf> {
    if dotted.is_empty() {
        return Some(base.join("__init__.py")).filter(|p| p.is_file());
    }
    let module = dotted.split('.').fold(base.to_path_buf(), |path, part| path.join(part));
    let name = module.file_name()?.to_str()?;
    [module.with_file_name(format!("{name}.py")), module.join("__init__.py"), module.with_file_name(format!("{name}.pyi")), module.join("__init__.pyi")]
        .into_iter()
        .find(|p| p.is_file())
}

/// Where Python looks for a module not written with dots: the project's folder and its `src`, each folder from
/// there down to the file's, then the packages installed in the project's own environment.
fn python_roots(from: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut down: Vec<&Path> = upward(from, folders).collect();
    down.reverse();
    let mut roots: Vec<PathBuf> = vec![];
    if let Some(top) = down.first() {
        roots.extend([top.to_path_buf(), top.join("src")]);
    }
    roots.extend(down.iter().skip(1).map(|d| d.to_path_buf()));
    for top in down.first().into_iter().copied().chain(folders.iter().map(PathBuf::as_path)) {
        for env in [".venv", "venv"] {
            let versions = std::fs::read_dir(top.join(env).join("lib")).into_iter().flatten().flatten();
            roots.extend(versions.map(|v| v.path().join("site-packages")));
        }
    }
    roots
}

// ---------- Rust ----------

/// The file of the module `name` declared in the module file `module` (`mod name;`).
pub fn rust_child(module: &Path, name: &str) -> Option<PathBuf> {
    let dir = module.parent()?;
    let stem = module.file_stem()?.to_str()?;
    // `mod.rs`, `lib.rs` and `main.rs` keep their modules beside them; another file keeps them in a folder of its name.
    let beside = matches!(stem, "mod" | "lib" | "main");
    let mut homes = vec![if beside { dir.to_path_buf() } else { dir.join(stem) }];
    // A test, an example or a binary is the top of its own crate.
    if !beside && dir.file_name().is_some_and(|d| ["tests", "examples", "benches", "bin"].iter().any(|n| d == *n)) {
        homes.push(dir.to_path_buf());
    }
    homes.into_iter().flat_map(|home| [home.join(format!("{name}.rs")), home.join(name).join("mod.rs")]).find(|p| p.is_file())
}

/// The file of the module that `module` is declared in: `super`.
pub fn rust_parent(module: &Path) -> Option<PathBuf> {
    let dir = module.parent()?;
    let stem = module.file_stem()?.to_str()?;
    if matches!(stem, "lib" | "main") {
        return None;
    }
    let home = if stem == "mod" { dir.parent()? } else { dir };
    let named = home.parent().zip(home.file_name()).map(|(above, name)| above.join(format!("{}.rs", name.to_string_lossy())));
    [home.join("mod.rs"), home.join("lib.rs"), home.join("main.rs")].into_iter().chain(named).find(|p| p.is_file() && p != module)
}

/// The file at the top of the crate `file` is in: `crate`.
pub fn rust_root(file: &Path) -> PathBuf {
    let mut module = file.to_path_buf();
    for _ in 0..UP {
        match rust_parent(&module) {
            Some(parent) => module = parent,
            None => break,
        }
    }
    module
}

/// The value of `key = "…"` on a line of a TOML file.
fn toml_string<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.match_indices(key).find(|(i, _)| line[..*i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-')))?.0;
    let rest = line[at + key.len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    rest[1..].split(quote).next()
}

fn crate_name(name: &str) -> String {
    name.replace('-', "_")
}

/// The top file of the library in the package at `dir`.
fn rust_lib(dir: &Path) -> Option<PathBuf> {
    Some(dir.join("src/lib.rs")).filter(|p| p.is_file())
}

/// The top file of the crate that code in `file` calls `name`: its own package's library, a dependency given by
/// `path`, another member of the workspace, or a crate cargo downloaded.
pub fn rust_crate(file: &Path, name: &str) -> Option<PathBuf> {
    let wanted = crate_name(name);
    let mut lock = None;
    // The package's own name, where the dependency is given another: `gpui = { package = "gpui-pre" }`.
    let mut package = None;
    for dir in file.ancestors().skip(1).take(UP) {
        let Some(manifest) = read(&dir.join("Cargo.toml")) else { continue };
        if lock.is_none() {
            lock = Some(dir.join("Cargo.lock")).filter(|p| p.is_file());
        }
        let mut section = "";
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
                // `[dependencies.name]`, with its path on a later line.
                continue;
            }
            let own = section == "[package]" && toml_string(line, "name").is_some_and(|n| crate_name(n) == wanted);
            if own && let Some(lib) = rust_lib(dir) {
                return Some(lib);
            }
            // `name = { path = "../name" }`, `alias = { package = "name", path = "…" }`.
            let named = line.split('=').next().is_some_and(|key| crate_name(key.trim().trim_matches('"')) == wanted);
            let table = section.trim_matches(['[', ']']).rsplit('.').next().is_some_and(|last| crate_name(last) == wanted) && section.contains("dependencies");
            if named && section.contains("dependencies") || table {
                if let Some(lib) = toml_string(line, "path").and_then(|p| rust_lib(&tidy(&dir.join(p)))) {
                    return Some(lib);
                }
                package = package.or(toml_string(line, "package").map(crate_name));
            }
        }
        // Another member of the workspace, by the folders its `members` name.
        if manifest.contains("[workspace]") {
            for member in workspace_members(dir, &manifest) {
                let is =
                    read(&member.join("Cargo.toml")).is_some_and(|m| m.lines().any(|l| toml_string(l.trim(), "name").is_some_and(|n| crate_name(n) == wanted)));
                if is && let Some(lib) = rust_lib(&member) {
                    return Some(lib);
                }
            }
        }
    }
    downloaded_crate(file, lock.as_deref(), package.as_deref().unwrap_or(&wanted))
}

/// The folders a workspace's `members = ["crates/*", "tools/x"]` names.
fn workspace_members(dir: &Path, manifest: &str) -> Vec<PathBuf> {
    let Some(list) = manifest.split_once("members").and_then(|(_, rest)| rest.split_once('[')).and_then(|(_, rest)| rest.split_once(']')).map(|(list, _)| list)
    else {
        return vec![];
    };
    let mut out = vec![];
    for member in list.split(',').map(|m| m.trim().trim_matches(['"', '\''])).filter(|m| !m.is_empty()) {
        match member.strip_suffix("/*") {
            Some(parent) => out.extend(std::fs::read_dir(dir.join(parent)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())),
            None => out.push(dir.join(member)),
        }
    }
    out
}

/// A crate from crates.io, where cargo unpacked its source: the version Cargo.lock names, or, from inside
/// another downloaded crate, the newest one beside it.
fn downloaded_crate(file: &Path, lock: Option<&Path>, wanted: &str) -> Option<PathBuf> {
    let is = |folder: &str, version: Option<&str>| {
        let Some((name, found)) = folder.rsplit_once('-').filter(|(_, v)| v.starts_with(|c: char| c.is_ascii_digit())) else { return false };
        crate_name(name) == wanted && version.is_none_or(|v| v == found)
    };
    // 1.0.30 is newer than 1.0.5: by its numbers, not its letters.
    let numbers = |dir: &PathBuf| -> Vec<u64> {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.rsplit('-').next().unwrap_or("").split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    let sources = |registry: &Path, version: Option<&str>| {
        let indexes = std::fs::read_dir(registry).into_iter().flatten().flatten().map(|e| e.path());
        let crates = indexes.flat_map(|index| std::fs::read_dir(index).into_iter().flatten().flatten().map(|e| e.path()));
        let found = crates.filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| is(n, version)));
        found.max_by_key(numbers).and_then(|dir| rust_lib(&dir))
    };
    // Inside a downloaded crate there is no Cargo.lock to name versions: `…/registry/src/<index>/<crate>/…`.
    let around = file.ancestors().find(|d| d.ends_with("registry/src"));
    let version = if around.is_some() { None } else { Some(locked_version(&read_lock(lock?)?, wanted)?) };
    let cargo = || std::env::var_os("CARGO_HOME").map_or_else(|| crate::paths::home().join(".cargo"), PathBuf::from);
    sources(&around.map_or_else(|| cargo().join("registry/src"), Path::to_path_buf), version.as_deref())
}

fn read_lock(lock: &Path) -> Option<String> {
    // Cargo.lock grows with the project; 8 MB is far above any seen.
    std::fs::metadata(lock).ok().filter(|m| m.len() <= 8 * MAX_CONFIG).and_then(|_| std::fs::read_to_string(lock).ok())
}

/// The version of a package in Cargo.lock: `name = "x"` with `version = "1.2.3"` on the next line.
fn locked_version(lock: &str, wanted: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if toml_string(line, "name").is_some_and(|n| crate_name(n) == wanted) {
            return lines.next().and_then(|next| toml_string(next, "version")).map(str::to_string);
        }
    }
    None
}

// ---------- Go ----------

/// The folder of the package a Go import names: in this module, its `vendor` folder, or Go's own library.
pub fn go_package(from: &Path, import: &str) -> Option<PathBuf> {
    let found = from.ancestors().skip(1).take(UP).find_map(|root| {
        let module = read(&root.join("go.mod"))?;
        let name = module.lines().find_map(|l| l.trim().strip_prefix("module "))?.trim().trim_matches('"');
        let inside = if import == name {
            Some(root.to_path_buf())
        } else {
            import.strip_prefix(name).and_then(|rest| rest.strip_prefix('/')).map(|rest| root.join(rest))
        };
        Some(inside.unwrap_or_else(|| root.join("vendor").join(import)))
    });
    let library = || {
        let set = std::env::var_os("GOROOT").map(PathBuf::from);
        let usual = ["/usr/local/go", "/opt/homebrew/opt/go/libexec", "/usr/local/opt/go/libexec", "/usr/lib/go"].map(PathBuf::from);
        set.into_iter().chain(usual).map(|root| root.join("src").join(import)).find(|p| p.is_dir())
    };
    found.filter(|dir| dir.is_dir()).or_else(library)
}

/// A package's files, by name, without its tests.
pub fn go_files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<PathBuf> = entries
        .filter(|p| p.extension().is_some_and(|e| e == "go") && !p.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_test.go")) && p.is_file())
        .collect();
    files.sort();
    files
}

/// The file to show for a package as a whole: the one named after it, its `doc.go`, or its first.
pub fn go_front(dir: &Path) -> Option<PathBuf> {
    let files = go_files(dir);
    let named = dir.file_name().map(|n| dir.join(format!("{}.go", n.to_string_lossy())));
    named.into_iter().chain([dir.join("doc.go")]).find(|p| files.contains(p)).or_else(|| files.into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder of files to look in: each `(path, text)` is written under it.
    fn project(files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tern-modules-{}-{}", std::process::id(), crate::store::new_id()));
        for (path, text) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn script_paths_beside_the_file() {
        let dir = project(&[
            ("src/app.ts", ""),
            ("src/utils/format.ts", ""),
            ("src/utils/index.ts", ""),
            ("src/view.tsx", ""),
            ("src/data.json", "{}"),
            ("src/old.js", ""),
            ("src/logo.svg", ""),
            ("src/types.d.ts", ""),
        ]);
        let from = dir.join("src/app.ts");
        let to = |spec: &str| script(&from, spec, std::slice::from_ref(&dir)).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(to("./utils/format").as_deref(), Some("src/utils/format.ts"));
        assert_eq!(to("./utils/format.js").as_deref(), Some("src/utils/format.ts"), "written as the build names it");
        assert_eq!(to("./utils").as_deref(), Some("src/utils/index.ts"), "a folder's index");
        assert_eq!(to("./view").as_deref(), Some("src/view.tsx"));
        assert_eq!(to("./data.json").as_deref(), Some("src/data.json"));
        assert_eq!(to("./old").as_deref(), Some("src/old.js"));
        assert_eq!(to("./logo.svg?raw").as_deref(), Some("src/logo.svg"));
        assert_eq!(to("./types").as_deref(), Some("src/types.d.ts"));
        assert_eq!(to("../src/utils/../view").as_deref(), Some("src/view.tsx"));
        assert_eq!(to("./missing"), None);
        assert_eq!(to(""), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn script_aliases_from_tsconfig() {
        let dir = project(&[
            // With comments and a comma before the closing bracket, as people write it.
            (
                "tsconfig.json",
                "{\n  // the base\n  \"extends\": \"./config/base\",\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"], \"@/lib/*\": [\"./lib/*\",], } /* done */ },\n}\n",
            ),
            ("config/base.json", "{ \"compilerOptions\": { \"baseUrl\": \"..\", \"paths\": { \"shared\": [\"shared/main.ts\"] } } }"),
            ("src/pages/home.tsx", ""),
            ("src/components/button.tsx", ""),
            ("lib/date.ts", ""),
            ("shared/main.ts", ""),
            ("vendor/thing.ts", ""),
        ]);
        let from = dir.join("src/pages/home.tsx");
        let to = |spec: &str| script(&from, spec, std::slice::from_ref(&dir)).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(to("@/components/button").as_deref(), Some("src/components/button.tsx"));
        assert_eq!(to("@/lib/date").as_deref(), Some("lib/date.ts"), "the longer pattern wins");
        assert_eq!(to("shared").as_deref(), Some("shared/main.ts"), "from the file it extends");
        assert_eq!(to("vendor/thing").as_deref(), Some("vendor/thing.ts"), "from that file's baseUrl");
        assert_eq!(to("@/nothing"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    // A package of the project is a link in node_modules, made here the way Unix makes one.
    #[cfg(unix)]
    #[test]
    fn script_packages() {
        let dir = project(&[
            ("app/src/main.ts", ""),
            ("node_modules/plain/package.json", "{ \"main\": \"lib/main.js\" }"),
            ("node_modules/plain/lib/main.js", ""),
            ("node_modules/plain/lib/extra.js", ""),
            ("node_modules/typed/package.json", "{ \"main\": \"index.js\", \"types\": \"index.d.ts\" }"),
            ("node_modules/typed/index.js", ""),
            ("node_modules/typed/index.d.ts", ""),
            ("node_modules/@scope/kit/package.json", "{ \"exports\": { \".\": { \"import\": \"./dist/kit.mjs\" } } }"),
            ("node_modules/@scope/kit/dist/kit.mjs", ""),
            ("node_modules/untyped/index.js", ""),
            ("node_modules/@types/untyped/index.d.ts", ""),
            ("packages/ui/package.json", "{ \"main\": \"dist/index.js\" }"),
            ("packages/ui/src/index.ts", ""),
            ("packages/ui/src/button.tsx", ""),
        ]);
        std::os::unix::fs::symlink("../packages/ui", dir.join("node_modules/ui")).unwrap();
        let from = dir.join("app/src/main.ts");
        let to = |spec: &str| script(&from, spec, std::slice::from_ref(&dir)).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(to("plain").as_deref(), Some("node_modules/plain/lib/main.js"));
        assert_eq!(to("plain/lib/extra").as_deref(), Some("node_modules/plain/lib/extra.js"));
        assert_eq!(to("typed").as_deref(), Some("node_modules/typed/index.d.ts"), "types say more than the built file");
        assert_eq!(to("@scope/kit").as_deref(), Some("node_modules/@scope/kit/dist/kit.mjs"));
        assert_eq!(to("untyped").as_deref(), Some("node_modules/untyped/index.js"));
        assert_eq!(to("ui").as_deref(), Some("packages/ui/src/index.ts"), "the project's own package: its sources, not the link");
        assert_eq!(to("ui/button").as_deref(), Some("packages/ui/src/button.tsx"));
        assert_eq!(to("absent"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn python_modules() {
        let dir = project(&[
            ("app/__init__.py", ""),
            ("app/main.py", ""),
            ("app/models/__init__.py", ""),
            ("app/models/user.py", ""),
            ("app/services/billing.py", ""),
            ("src/tools/clean.py", ""),
            ("settings.py", ""),
            (".venv/lib/python3.13/site-packages/requests/__init__.py", ""),
        ]);
        let folders = [dir.clone()];
        let to = |from: &str, spec: &str| python(&dir.join(from), spec, &folders).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(to("app/main.py", ".models").as_deref(), Some("app/models/__init__.py"));
        assert_eq!(to("app/main.py", ".models.user").as_deref(), Some("app/models/user.py"));
        assert_eq!(to("app/models/user.py", "..services.billing").as_deref(), Some("app/services/billing.py"));
        assert_eq!(to("app/models/user.py", "..").as_deref(), Some("app/__init__.py"));
        assert_eq!(to("app/models/user.py", "app.services.billing").as_deref(), Some("app/services/billing.py"), "from the project's folder");
        assert_eq!(to("app/main.py", "settings").as_deref(), Some("settings.py"));
        assert_eq!(to("app/main.py", "tools.clean").as_deref(), Some("src/tools/clean.py"), "from src");
        assert_eq!(to("app/main.py", "requests").as_deref(), Some(".venv/lib/python3.13/site-packages/requests/__init__.py"));
        assert_eq!(to("app/main.py", "os"), None, "Python's own library is not in the project");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rust_modules() {
        let dir = project(&[
            (
                "Cargo.toml",
                "[package]\nname = \"demo-app\"\n\n[dependencies]\nhelper = { path = \"crates/helper\" }\nrenamed = { package = \"real-name\", path = \"crates/real\" }\n\n[workspace]\nmembers = [\"crates/*\"]\n",
            ),
            ("src/lib.rs", ""),
            ("src/main.rs", ""),
            ("src/git.rs", ""),
            ("src/terminal/mod.rs", ""),
            ("src/terminal/view.rs", ""),
            ("src/terminal/view/paint.rs", ""),
            ("tests/all.rs", ""),
            ("tests/common/mod.rs", ""),
            ("crates/helper/Cargo.toml", "[package]\nname = \"helper\"\n"),
            ("crates/helper/src/lib.rs", ""),
            ("crates/real/Cargo.toml", "[package]\nname = \"real-name\"\n"),
            ("crates/real/src/lib.rs", ""),
            ("crates/other/Cargo.toml", "[package]\nname = \"other-one\"\n"),
            ("crates/other/src/lib.rs", ""),
        ]);
        let rel = |p: Option<PathBuf>| p.map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        let child = |module: &str, name: &str| rel(rust_child(&dir.join(module), name));
        assert_eq!(child("src/lib.rs", "git").as_deref(), Some("src/git.rs"));
        assert_eq!(child("src/lib.rs", "terminal").as_deref(), Some("src/terminal/mod.rs"));
        assert_eq!(child("src/terminal/mod.rs", "view").as_deref(), Some("src/terminal/view.rs"));
        assert_eq!(child("src/terminal/view.rs", "paint").as_deref(), Some("src/terminal/view/paint.rs"));
        assert_eq!(child("tests/all.rs", "common").as_deref(), Some("tests/common/mod.rs"));
        assert_eq!(child("src/lib.rs", "nothing"), None);
        let parent = |module: &str| rel(rust_parent(&dir.join(module)));
        assert_eq!(parent("src/git.rs").as_deref(), Some("src/lib.rs"));
        assert_eq!(parent("src/terminal/view.rs").as_deref(), Some("src/terminal/mod.rs"));
        assert_eq!(parent("src/terminal/view/paint.rs").as_deref(), Some("src/terminal/view.rs"));
        assert_eq!(parent("src/terminal/mod.rs").as_deref(), Some("src/lib.rs"));
        assert_eq!(parent("src/lib.rs"), None);
        assert_eq!(rel(Some(rust_root(&dir.join("src/terminal/view/paint.rs")))).as_deref(), Some("src/lib.rs"));
        assert_eq!(rel(Some(rust_root(&dir.join("tests/all.rs")))).as_deref(), Some("tests/all.rs"), "a test is its own crate");
        let krate = |from: &str, name: &str| rel(rust_crate(&dir.join(from), name));
        assert_eq!(krate("tests/all.rs", "demo_app").as_deref(), Some("src/lib.rs"), "the package's own library");
        assert_eq!(krate("src/git.rs", "helper").as_deref(), Some("crates/helper/src/lib.rs"));
        assert_eq!(krate("src/git.rs", "renamed").as_deref(), Some("crates/real/src/lib.rs"));
        assert_eq!(krate("crates/helper/src/lib.rs", "other_one").as_deref(), Some("crates/other/src/lib.rs"), "another member of the workspace");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rust_crates_cargo_downloaded() {
        let dir = project(&[
            ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
            ("app/Cargo.lock", "[[package]]\nname = \"serde-json\"\nversion = \"1.0.2\"\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n"),
            ("app/src/main.rs", ""),
            ("registry/src/index-1/serde-json-1.0.2/src/lib.rs", ""),
            ("registry/src/index-1/serde-json-1.0.9/src/lib.rs", ""),
            ("registry/src/index-1/serde-1.0.5/src/lib.rs", ""),
            ("registry/src/index-1/serde-1.0.30/src/lib.rs", ""),
            (
                "registry/src/index-1/user-0.1.0/Cargo.toml",
                "[package]\nname = \"user\"\n\n[dependencies]\njson = { package = \"serde-json\", version = \"1\" }\nserde = \"1\"\n",
            ),
            ("registry/src/index-1/user-0.1.0/src/lib.rs", ""),
        ]);
        let lock = dir.join("app/Cargo.lock");
        assert_eq!(locked_version(&fs::read_to_string(&lock).unwrap(), "serde_json").as_deref(), Some("1.0.2"));
        // From inside one downloaded crate, another is the newest of the ones beside it.
        let from = dir.join("registry/src/index-1/user-0.1.0/src/lib.rs");
        let krate = |name: &str| rust_crate(&from, name).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(krate("serde").as_deref(), Some("registry/src/index-1/serde-1.0.30/src/lib.rs"), "1.0.30 is newer than 1.0.5");
        assert_eq!(krate("json").as_deref(), Some("registry/src/index-1/serde-json-1.0.9/src/lib.rs"), "under the package's own name");
        assert_eq!(krate("nothing"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn go_packages() {
        let dir = project(&[
            ("go.mod", "module example.com/shop\n\ngo 1.22\n"),
            ("main.go", ""),
            ("store/store.go", ""),
            ("store/cache.go", ""),
            ("store/store_test.go", ""),
            ("api/handlers.go", ""),
            ("api/doc.go", ""),
            ("vendor/github.com/lib/pq/conn.go", ""),
        ]);
        let from = dir.join("main.go");
        let to = |import: &str| go_package(&from, import).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned());
        assert_eq!(to("example.com/shop/store").as_deref(), Some("store"));
        assert_eq!(to("example.com/shop").as_deref(), Some(""));
        assert_eq!(to("github.com/lib/pq").as_deref(), Some("vendor/github.com/lib/pq"));
        assert_eq!(to("example.com/elsewhere/thing"), None);
        let names = |files: Vec<PathBuf>| files.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(go_files(&dir.join("store"))), ["cache.go", "store.go"], "without the tests");
        assert_eq!(names(go_front(&dir.join("store")).into_iter().collect()), ["store.go"], "the file named after the package");
        assert_eq!(names(go_front(&dir.join("api")).into_iter().collect()), ["doc.go"]);
        assert_eq!(go_front(&dir.join("nothing")), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_files_with_comments_are_read() {
        let json = relaxed_json("{ \"a\": \"// not a comment\", /* one */ \"b\": [1, 2,], // two\n \"c\": \"quote \\\" in\", }").unwrap();
        assert_eq!(json["a"], "// not a comment");
        assert_eq!(json["b"], serde_json::json!([1, 2]));
        assert_eq!(json["c"], "quote \" in");
        assert!(relaxed_json("{ nope").is_none());
        assert_eq!(toml_string("helper = { path = \"../helper\" }", "path"), Some("../helper"));
        assert_eq!(toml_string("xpath = \"no\"", "path"), None);
        assert_eq!(toml_string("name = 'single'", "name"), Some("single"));
    }
}
