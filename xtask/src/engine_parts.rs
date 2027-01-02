// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `cargo xtask engine-parts`: the engine falls into six parts, and a part names only what is in
//! itself and in the parts it stands on, so that each can become a crate of its own (#2688).
//! [`PARTS`] says which file belongs where; docs/architecture.md says what each part is for.
//!
//! The rules:
//! - Every file of `crates/engine/src` belongs to one part: the one [`PARTS`] names it in, or else
//!   the one of the file above it (`cmd/calendar/share.rs` goes with `cmd/calendar.rs`).
//! - A name taken from a part the file's own doesn't stand on is a **tie**. The ties there were when
//!   the check came in are in `xtask/engine-ties.txt`, a line for each file and name. A new one
//!   fails, and so does a line whose tie is gone. Where a new one is right, its line is added with the
//!   reason after it (`cmd/x.rs cmd::y::z  # why`), and the review of the pull request decides on it.
//!
//! It reads paths in the source (`crate::…`, `super::…`, `use` trees, and what goes through a module
//! a `use` brought in); comments, strings and tests are left out. What it can't see: this reads
//! text, not types. A method call (`s.print_pdf(…)`), a field, and what a macro writes pass unseen.
//! A name handed on by a `pub use` counts where it is handed on, not where it is then used.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use crate::account_list::test_modules;
use crate::test_files::is_test_file;
use crate::wasm_clock::code_only;

pub const LIST: &str = "xtask/engine-ties.txt";
const SRC: &str = "crates/engine/src/";

/// A part of the engine: its name, the parts it stands on, and its files.
pub struct Part {
    pub name: &'static str,
    pub on: Vec<&'static str>,
    pub files: Vec<&'static str>,
}

/// The parts, from the lowest up, as `xtask/engine-parts.txt` has them.
pub static PARTS: LazyLock<Vec<Part>> = LazyLock::new(|| read_parts(include_str!("../engine-parts.txt")));

/// The parts `text` lists: a line `name: the parts it stands on` for each, and its files under it.
fn read_parts(text: &'static str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some((name, on)) = line.split_once(':') {
            parts.push(Part { name, on: on.split_whitespace().collect(), files: Vec::new() });
        } else if let Some(part) = parts.last_mut() {
            part.files.push(line);
        }
    }
    parts
}

/// The part the file (`cmd/calendar/share.rs`, below `crates/engine/src`) belongs to.
pub fn part_of(file: &str) -> Option<&'static Part> {
    let named = |file: &str| PARTS.iter().find(|p| p.files.contains(&file));
    let mut file = file.to_string();
    loop {
        if let Some(part) = named(&file) {
            return Some(part);
        }
        file = format!("{}.rs", file.rsplit_once('/')?.0);
    }
}

/// The module a file is: `cmd/calendar/share.rs` is `cmd::calendar::share`, `lib.rs` the root.
fn module_of(file: &str) -> Vec<String> {
    let name = file.strip_suffix(".rs").unwrap_or(file);
    let name = name.strip_suffix("/mod").unwrap_or(name);
    if name == "lib" { Vec::new() } else { name.split('/').map(str::to_string).collect() }
}

/// `code` ([`code_only`]) with every item, field or statement under a `#[cfg(test)]` (or a
/// `#[cfg(any(test, …))]`) turned to spaces.
fn without_tests(code: &str) -> String {
    let mut out = code.to_string();
    let mut from = 0;
    while let Some(at) = out.get(from..).and_then(|rest| rest.find("#[cfg(")).map(|i| from + i) {
        from = at + "#[cfg(".len();
        let Some(close) = out.get(from..).and_then(|rest| rest.find(")]")).map(|i| from + i + 2) else { break };
        let on = out.get(from..close).unwrap_or_default();
        if !is_for_tests(on.strip_suffix(")]").unwrap_or(on)) {
            continue;
        }
        let end = item_end(&out, close);
        let blank: String = out.get(at..end).unwrap_or_default().chars().map(|c| if c == '\n' { c } else { ' ' }).collect();
        out = format!("{}{blank}{}", out.get(..at).unwrap_or_default(), out.get(end..).unwrap_or_default());
    }
    out
}

/// Whether the condition of a `#[cfg(…)]` holds in tests alone: `test`, an `all(…)` with it in any
/// place, or an `any(…)` of it and features (`test-support`).
fn is_for_tests(condition: &str) -> bool {
    let condition = condition.trim();
    let of = |kind: &str| condition.strip_prefix(kind).and_then(|rest| rest.trim_start().strip_prefix('(')).and_then(|rest| rest.strip_suffix(')'));
    if let Some(inside) = of("all") {
        return arguments(inside).iter().any(|a| is_for_tests(a));
    }
    if let Some(inside) = of("any") {
        let all = arguments(inside);
        return all.iter().any(|a| is_for_tests(a)) && all.iter().all(|a| is_for_tests(a) || a.starts_with("feature"));
    }
    condition == "test"
}

/// What stands between the commas of `text` that are in no brackets of their own.
fn arguments(text: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let parts = text.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ',' && depth == 0
    });
    parts.map(str::trim).filter(|a| !a.is_empty()).collect()
}

/// Where what the attributes (`#[…]`) at `from` are of begins: `from`, when there are none.
fn after_attributes(code: &str, mut from: usize) -> usize {
    loop {
        let rest = code.get(from..).unwrap_or_default();
        let attribute = rest.trim_start();
        if !attribute.starts_with("#[") {
            return from;
        }
        let mut depth = 0usize;
        let end = attribute.char_indices().find_map(|(i, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            (c == ']' && depth == 0).then_some(i + 1)
        });
        let Some(end) = end else { return from };
        from += rest.len() - attribute.len() + end;
    }
}

/// Where what begins at `from` ends: after its `;` or its `{ … }` (an `if`'s last `else` included), or, for a field or an argument,
/// at the `,` or the closing bracket after it. (A `let`, a `static` or a constant ends only at its
/// `;`: what it is set to may have several `{ … }`.)
fn item_end(code: &str, from: usize) -> usize {
    let from = after_attributes(code, from);
    // (A `pub` says nothing of which it is: a field has one too.)
    let after_pub = code.get(from..).unwrap_or_default().trim_start();
    let after_pub = after_pub.strip_prefix("pub").filter(|rest| rest.starts_with([' ', '(', '\n'])).map_or(after_pub, str::trim_start);
    let after_pub = after_pub.strip_prefix('(').and_then(|rest| rest.split_once(')')).map_or(after_pub, |(_, rest)| rest);
    // (A `{ … }` by itself is no item: its first word is of something inside it.)
    let after_pub = if after_pub.starts_with('{') { "" } else { after_pub };
    let mut words = after_pub.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty());
    let word = words.next().unwrap_or_default();
    let is_item = matches!(
        word,
        "fn" | "async" | "impl" | "struct" | "enum" | "use" | "mod" | "const" | "static" | "type" | "trait" | "let" | "unsafe" | "extern"
    );
    // (`const fn`, `const unsafe fn`, `const extern "C" fn` have a body.)
    let has_body = matches!(words.next(), Some("fn" | "unsafe" | "async" | "extern"));
    let to_semicolon = matches!(word, "let" | "static") || word == "const" && !has_body;
    let (mut depth, mut angles, mut before) = (0usize, 0usize, ' ');
    // (`[u8; 4]` may be written `IntoIter<u8, { 1 + 3 }>`: a `{ … }` of a type is no body.)
    let mut of_a_type = false;
    for (i, c) in code.get(from..).unwrap_or_default().char_indices() {
        let at = from + i;
        match c {
            '{' | '(' | '[' => {
                of_a_type = if depth == 0 { angles > 0 } else { of_a_type };
                depth += 1;
            }
            '}' | ')' | ']' if depth == 0 => return at,
            '}' if depth == 1 && !to_semicolon && !of_a_type => {
                let rest = code.get(at + 1..).unwrap_or_default().trim_start();
                let goes_on = word == "if" && rest.strip_prefix("else").is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '{'));
                if !goes_on {
                    return at + 1;
                }
                depth = 0;
            }
            '}' | ')' | ']' => depth -= 1,
            ';' if depth == 0 => return at + 1,
            // (`HashMap<String, u8>`: a `<` right after a name or a `::` opens what a type is given.)
            '<' if before.is_alphanumeric() || matches!(before, '_' | ':') => angles += 1,
            '>' if !matches!(before, '-' | '=') => angles = angles.saturating_sub(1),
            ',' if depth == 0 && angles == 0 && !is_item => return at,
            _ => {}
        }
        before = c;
    }
    code.len()
}

/// The words, `::`s and other signs of `code`, each with its line (from 1).
fn tokens(code: &str) -> Vec<(usize, &str)> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (n, line) in code.lines().enumerate() {
        let mut rest = line.trim_start();
        while let Some(c) = rest.chars().next() {
            // (`r#name` is `name`.)
            if let Some(raw) = rest.strip_prefix("r#").filter(|raw| raw.starts_with(ident)) {
                rest = raw;
                continue;
            }
            let len = if ident(c) {
                rest.find(|c| !ident(c)).unwrap_or(rest.len())
            } else if rest.starts_with("::") {
                2
            } else {
                c.len_utf8()
            };
            let (token, after) = rest.split_at(len);
            out.push((n + 1, token));
            rest = after.trim_start();
        }
    }
    out
}

/// A path as written, its line, and, in a `use`, the name it goes by in the file from there on, and
/// whether others have it from there too (`pub use`).
struct Written<'a> {
    line: usize,
    path: Vec<&'a str>,
    used_as: Option<&'a str>,
    passed_on: bool,
}

/// The branches of the `use` tree at `i`, with `before` standing in front of it; `i` ends up behind it.
fn use_tree<'a>(tokens: &[(usize, &'a str)], i: &mut usize, before: &[&'a str], out: &mut Vec<Written<'a>>) {
    let at = |i: usize| tokens.get(i).copied().unwrap_or((0, ""));
    let mut path = before.to_vec();
    loop {
        let (line, token) = at(*i);
        match token {
            "" | ";" | "," | "}" | "as" => {
                // (`{self}` is the module in front of it.)
                if path.len() > 1 && path.last() == Some(&"self") {
                    path.pop();
                }
                let used_as = if token == "as" { Some(at(*i + 1).1) } else { path.last().copied() };
                *i += if token == "as" { 2 } else { 0 };
                return out.push(Written { line, path, used_as, passed_on: false });
            }
            "{" => {
                *i += 1;
                while !matches!(at(*i).1, "" | ";" | "}") {
                    use_tree(tokens, i, &path, out);
                    *i += usize::from(at(*i).1 == ",");
                }
                *i += 1;
                return;
            }
            "::" => {}
            word => path.push(word),
        }
        *i += 1;
    }
}

/// Every path in `code` of two words or more, and each branch of its `use` trees.
fn paths(code: &str) -> Vec<Written<'_>> {
    let tokens = tokens(code);
    let at = |i: usize| tokens.get(i).map_or("", |(_, t)| *t);
    let is_word = |i: usize| at(i).starts_with(|c: char| c.is_alphabetic() || c == '_');
    let (mut out, mut i) = (Vec::new(), 0);
    while let Some((line, token)) = tokens.get(i).copied() {
        i += 1;
        // (`impl Trait + use<'_>` brings nothing in.)
        if token == "use" && at(i) != "<" {
            let from = out.len();
            // (`pub use`, `pub(crate) use`.)
            let passed_on = i >= 2 && matches!(at(i - 2), "pub" | ")");
            use_tree(&tokens, &mut i, &[], &mut out);
            out.iter_mut().skip(from).for_each(|w| w.passed_on = passed_on);
        } else if is_word(i - 1) && at(i) == "::" && (i < 2 || at(i - 2) != "::") {
            let mut path = vec![token];
            while at(i) == "::" && is_word(i + 1) {
                path.push(at(i + 1));
                i += 2;
            }
            out.push(Written { line, path, used_as: None, passed_on: false });
        }
    }
    out
}

/// The engine's modules: what each is called, and its file.
type Modules = BTreeMap<Vec<String>, String>;

/// The modules the `use`s of a file brought in, by the name they go by there. A name that two
/// functions each gave a module of their own stands for both: a tie too many is seen, one too few
/// isn't.
#[derive(Default)]
struct BroughtIn<'a> {
    named: HashMap<&'a str, BTreeSet<Vec<String>>>,
    /// Those of which all was brought in (`use crate::cmd::*`), the modules below them too.
    globs: BTreeSet<Vec<String>>,
}

impl<'a> BroughtIn<'a> {
    /// What the `use`s among `written` bring in. One may go by a name that another brought in,
    /// whichever stands first, so they are read until nothing new comes of it.
    fn of(modules: &Modules, here: &[String], written: &[Written<'a>]) -> Self {
        let mut all = BroughtIn::default();
        loop {
            let mut new = false;
            for w in written {
                let Some(name) = w.used_as else { continue };
                let (is_glob, path) = match w.path.split_last() {
                    Some((&"*", of)) => (true, of),
                    _ => (false, w.path.as_slice()),
                };
                for module in whole(modules, here, &all, path).into_iter().filter(|path| modules.contains_key(path)) {
                    new |= if is_glob { all.globs.insert(module) } else { all.named.entry(name).or_default().insert(module) };
                }
            }
            if !new {
                return all;
            }
        }
    }

    /// The modules that `name`, the first word of a path in the module `here`, may stand for: those
    /// named in a `use` anywhere in the file, one right below `here`, and those a `*` brought in.
    /// (Which of them it is here isn't told apart: a `use` may be another function's.)
    fn standing_for(&self, modules: &Modules, here: &[String], name: &str) -> Vec<Vec<String>> {
        let below = |module: &[String]| module.iter().cloned().chain([name.to_string()]).collect::<Vec<_>>();
        let beside = self.globs.iter().map(Vec::as_slice).chain([here]).map(below).filter(|path| modules.contains_key(path));
        let all: BTreeSet<_> = self.named.get(name).into_iter().flatten().cloned().chain(beside).collect();
        all.into_iter().collect()
    }
}

/// The whole path, from the root of the crate, of `path` as written in the module `here`, or each
/// it may be; none when it isn't the engine's.
fn whole(modules: &Modules, here: &[String], brought_in: &BroughtIn<'_>, path: &[&str]) -> Vec<Vec<String>> {
    let Some((first, rest)) = path.split_first() else { return Vec::new() };
    let ups = path.iter().take_while(|w| **w == "super").count();
    let (mut out, rest) = match *first {
        "crate" => (vec![Vec::new()], rest),
        "self" => (vec![here.to_vec()], rest),
        "super" => {
            let above = here.get(..here.len().saturating_sub(ups)).unwrap_or_default();
            (vec![above.to_vec()], path.get(ups..).unwrap_or_default())
        }
        name => (brought_in.standing_for(modules, here, name), rest),
    };
    for path in &mut out {
        path.extend(rest.iter().map(ToString::to_string));
    }
    out
}

/// The names the file `file`, whose text is `text`, takes from the engine's other files: each with
/// the file it is in and the first line it is taken on.
fn names(modules: &Modules, file: &str, text: &str) -> BTreeMap<(String, String), usize> {
    let here = module_of(file);
    let code = without_tests(&code_only(text));
    let written = paths(&code);
    let brought_in = BroughtIn::of(modules, &here, &written);
    let mut out = BTreeMap::new();
    for w in &written {
        // The longest start of the path that is a module, and the word after it. (A module named
        // whole is no tie yet: what is then taken from it is. One passed on to others is: they
        // take from it by this file's name.)
        for path in whole(modules, &here, &brought_in, &w.path) {
            let end = if w.passed_on { path.len() + 1 } else { path.len() };
            if !w.passed_on && modules.contains_key(&path) {
                continue;
            }
            let Some((n, of)) = (0..end).rev().find_map(|n| Some((n, modules.get(path.get(..n)?)?))) else { continue };
            if of != file {
                out.entry((of.clone(), path.get(..=n).unwrap_or(&path).join("::"))).or_insert(w.line);
            }
        }
    }
    out
}

/// A name `file` takes from a part its own doesn't stand on.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tie {
    pub file: String,
    pub name: String,
    pub line: usize,
    pub from: &'static str,
    pub to: &'static str,
}

impl Tie {
    /// The line of [`LIST`] it is.
    pub fn listed(&self) -> String {
        format!("{} {}", self.file, self.name)
    }
}

/// The ties of the engine's files (below `crates/engine/src`, tests left out), or the files that are
/// in no part and those [`PARTS`] names that aren't there.
pub fn ties(files: &[(String, String)]) -> Result<Vec<Tie>, String> {
    let mut wrong = Vec::new();
    for (file, _) in files.iter().filter(|(f, _)| part_of(f).is_none()) {
        wrong.push(format!("{SRC}{file} is in no part: add it to the one it is about in xtask/engine-parts.txt"));
    }
    for part in PARTS.iter() {
        for file in part.files.iter().filter(|f| !files.iter().any(|(there, _)| there == *f)) {
            wrong.push(format!("{SRC}{file} is no longer there: take it out of xtask/engine-parts.txt"));
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("\n"));
    }
    let modules: Modules = files.iter().map(|(f, _)| (module_of(f), f.clone())).collect();
    let mut out = Vec::new();
    for (file, text) in files {
        let Some(part) = part_of(file) else { continue };
        for ((of, name), line) in names(&modules, file, text) {
            let Some(to) = part_of(&of).filter(|to| to.name != part.name && !part.on.contains(&to.name)) else { continue };
            out.push(Tie { file: file.clone(), name, line, from: part.name, to: to.name });
        }
    }
    out.sort();
    Ok(out)
}

/// What is wrong, given the ties there are and the lines of the list: the new ties, and the lines
/// whose tie is gone.
pub fn problems<'a>(found: &'a [Tie], listed: &[&'a str]) -> (Vec<&'a Tie>, Vec<&'a str>) {
    let there: HashSet<String> = found.iter().map(Tie::listed).collect();
    let new = found.iter().filter(|t| !listed.contains(&t.listed().as_str())).collect();
    let gone = listed.iter().filter(|l| !there.contains(**l)).copied().collect();
    (new, gone)
}

/// The ties the text of [`LIST`] lists, each without the reason after its `#`, and the lines that have
/// a `#` and no reason.
pub fn listed_ties(text: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut ties, mut unsaid) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (tie, why) = line.split_once('#').map_or((line, None), |(tie, why)| (tie.trim_end(), Some(why.trim())));
        ties.push(tie);
        if why == Some("") {
            unsaid.push(tie);
        }
    }
    (ties, unsaid)
}

/// The engine's source files below `crates/engine/src`, tests left out, each with its text.
fn sources(root: &Path) -> Result<Vec<(String, String)>, String> {
    let (mut files, mut folders) = (Vec::new(), vec![String::new()]);
    while let Some(folder) = folders.pop() {
        let at = root.join(SRC).join(&folder);
        for entry in std::fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", at.display()))?;
            let name = format!("{folder}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                folders.push(format!("{name}/"));
            } else if name.ends_with(".rs") && !is_test_file(&name) {
                files.push((name, std::fs::read_to_string(entry.path()).map_err(|e| format!("{}: {e}", entry.path().display()))?));
            }
        }
    }
    let tests: HashSet<String> = files.iter().flat_map(|(f, text)| test_modules(&format!("{SRC}{f}"), text)).collect();
    files.retain(|(f, _)| !tests.contains(&format!("{SRC}{f}")));
    files.sort();
    Ok(files)
}

pub fn run(root: &Path) -> Result<(), String> {
    let files = sources(root)?;
    let found = ties(&files)?;
    let list = std::fs::read_to_string(root.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let (listed, unsaid) = listed_ties(&list);
    let (new, gone) = problems(&found, &listed);
    let mut errors = Vec::new();
    if !unsaid.is_empty() {
        errors.push(format!("say why after the `#` in {LIST}:\n  {}", unsaid.join("\n  ")));
    }
    if !new.is_empty() {
        let lines: Vec<String> = new.iter().map(|t| t.listed()).collect();
        let new: Vec<String> = new
            .iter()
            .map(|t| {
                let on = part_of(&t.file).map_or(String::new(), |p| p.on.join(", "));
                let on = if on.is_empty() { "names nothing above it".to_string() } else { format!("may name {on}") };
                format!("{SRC}{}:{} (part `{}`, which {on}) names `{}` (part `{}`)", t.file, t.line, t.from, t.name, t.to)
            })
            .collect();
        errors.push(format!(
            "a part of the engine names something of a part it doesn't stand on (docs/architecture.md, \"The parts of the engine\"):\n  {}\n\
             What to do, the first that fits:\n  \
             - move the function or type to the file of what it is about, in the lower part (a small helper most often)\n  \
             - move your code up, to the part that knows both\n  \
             - hand the value in from above, instead of fetching it from there\n\
             Code that moved to another file takes its line in {LIST} along. Where none of these fits, add its line with\n\
             the reason after a `#`, and say so in the pull request, whose review decides on it:\n  {}",
            new.join("\n  "),
            lines.join("\n  ")
        ));
    }
    if !gone.is_empty() {
        errors.push(format!("{} tie(s) are gone, well done; take their lines off {LIST}:\n  {}", gone.len(), gone.join("\n  ")));
    }
    if errors.is_empty() {
        println!("engine-parts: no new ties between the engine's parts ({} older ones still to undo)", listed.len());
        return Ok(());
    }
    Err(errors.join("\n"))
}

#[cfg(test)]
#[path = "engine_parts_tests.rs"]
mod tests;
