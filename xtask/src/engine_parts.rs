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
//!   fails, and so does a line whose tie is gone: the list only gets shorter.
//!
//! It reads paths in the source (`crate::…`, `super::…`, `use` trees, and what goes through a module
//! a `use` brought in); comments, strings and tests are left out. What it can't see: this reads
//! text, not types. A method call (`s.print_pdf(…)`), a field, and what a macro writes pass unseen.
//! A name handed on by a `pub use` counts where it is handed on, not where it is then used.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::account_list::test_modules;
use crate::test_files::is_test_file;
use crate::wasm_clock::code_only;

pub const LIST: &str = "xtask/engine-ties.txt";
const SRC: &str = "crates/engine/src/";

/// A part of the engine: its name, the parts it stands on, and its files.
pub struct Part {
    pub name: &'static str,
    pub on: &'static [&'static str],
    pub files: &'static [&'static str],
}

/// The parts, from the lowest up. A new file goes beside what it is about.
pub const PARTS: &[Part] = &[
    Part {
        name: "base",
        on: &[],
        files: &[
            "arrivals.rs",
            "attext.rs",
            "cmd/check_again.rs",
            "cmd/mod.rs",
            "columns.rs",
            "composing.rs",
            "conversations.rs",
            "counts.rs",
            "date_format.rs",
            "dav_raw.rs",
            "gmail.rs",
            "io.rs",
            "keys.rs",
            "lib.rs",
            "list.rs",
            "mailbox_lock.rs",
            "mark.rs",
            "opening.rs",
            "origins.rs",
            "rules_due.rs",
            "session.rs",
            "state.rs",
            "store.rs",
            "store_before.rs",
            "store_convert.rs",
            "store_export.rs",
            "store_index.rs",
            "store_pack.rs",
            "store_seal.rs",
            "store_stream.rs",
            "test_support.rs",
            "undo.rs",
            "unified.rs",
            "unpushed_cache.rs",
            "words.rs",
        ],
    },
    Part {
        name: "pim",
        on: &["base"],
        files: &[
            "cmd/calendar.rs",
            "cmd/calendar_extra.rs",
            "cmd/calendar_opened.rs",
            "cmd/calendar_reminders.rs",
            "cmd/calendar_settings.rs",
            "cmd/calendar_subscribed.rs",
            "cmd/categories_remote.rs",
            "cmd/category.rs",
            "cmd/contacts_move.rs",
            "cmd/contacts_remote.rs",
            "cmd/dav_account.rs",
            "cmd/dav_answers.rs",
            "cmd/dav_contacts.rs",
            "cmd/dav_contacts_up.rs",
            "cmd/dav_sync.rs",
            "cmd/line_marks.rs",
            "cmd/notes.rs",
            "cmd/organisation.rs",
            "cmd/people.rs",
            "cmd/people_merge.rs",
            "cmd/remote.rs",
            "cmd/repeats.rs",
            "cmd/tasks.rs",
            "cmd/tasks_remote.rs",
            "cmd/todo.rs",
            "cmd/zones.rs",
            "dav_aside.rs",
            "dav_cards.rs",
        ],
    },
    Part {
        name: "mail",
        on: &["base", "pim"],
        files: &[
            "cmd/attach_item.rs",
            "cmd/attached.rs",
            "cmd/compose.rs",
            "cmd/encrypting.rs",
            "cmd/folder.rs",
            "cmd/followup.rs",
            "cmd/format.rs",
            "cmd/item_from_message.rs",
            "cmd/junk.rs",
            "cmd/keys.rs",
            "cmd/mail.rs",
            "cmd/mail_source.rs",
            "cmd/pasted_pictures.rs",
            "cmd/picture.rs",
            "cmd/quote_edit.rs",
            "cmd/react.rs",
            "cmd/rules.rs",
            "cmd/rules_remote.rs",
            "cmd/save_all.rs",
            "cmd/save_picture.rs",
            "cmd/send_later.rs",
            "cmd/senders.rs",
            "cmd/signature.rs",
            "cmd/signing.rs",
            "cmd/snooze.rs",
            "cmd/undeliverable.rs",
            "cmd/unsubscribe.rs",
            "cmd/view.rs",
            "cmd/writing_tools.rs",
            "decrypt.rs",
            "digital_signature.rs",
            "picture_fit.rs",
            "private_keys.rs",
            "send_warnings.rs",
            "sender_warnings.rs",
            "shared.rs",
            "spelling.rs",
        ],
    },
    Part {
        name: "servers",
        on: &["base", "pim", "mail"],
        files: &[
            "cmd/account.rs",
            "cmd/auto_replies.rs",
            "cmd/device_limits.rs",
            "cmd/ews_directory.rs",
            "cmd/ews_down.rs",
            "cmd/ews_mail.rs",
            "cmd/ews_signature.rs",
            "cmd/ews_up.rs",
            "cmd/gmail_move.rs",
            "cmd/gone_folders.rs",
            "cmd/graph_down.rs",
            "cmd/graph_drafts.rs",
            "cmd/graph_mail.rs",
            "cmd/graph_place.rs",
            "cmd/graph_send.rs",
            "cmd/graph_switch.rs",
            "cmd/graph_up.rs",
            "cmd/imap_again.rs",
            "cmd/imap_fetch.rs",
            "cmd/jmap_down.rs",
            "cmd/jmap_mail.rs",
            "cmd/jmap_up.rs",
            "cmd/offline.rs",
            "cmd/search_server.rs",
            "cmd/send_receive.rs",
            "cmd/shared.rs",
            "cmd/sync_progress.rs",
            "cmd/thread_ids.rs",
            "cmd/unmarked_drafts.rs",
            "cmd/zimbra_down.rs",
            "cmd/zimbra_mail.rs",
        ],
    },
    Part {
        name: "import",
        on: &["base", "pim"],
        files: &[
            "cmd/import.rs",
            "cmd/imported_dupes.rs",
            "cmd/print.rs",
            "import_mbox.rs",
            "import_pst.rs",
            "import_tree.rs",
            "print.rs",
            "print_views.rs",
            "spill.rs",
            "system_fonts.rs",
        ],
    },
    Part {
        name: "top",
        on: &["base", "pim", "mail", "servers", "import"],
        files: &["agent.rs", "catalog.rs", "cmd/edit.rs", "cmd/file.rs", "cmd/help.rs", "cmd/registry.rs", "sample.rs", "sync_driver.rs"],
    },
];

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
        if !(on.starts_with("test)") || on.starts_with("any(test,") || on.starts_with("all(test,")) {
            continue;
        }
        let end = item_end(&out, close);
        let blank: String = out.get(at..end).unwrap_or_default().chars().map(|c| if c == '\n' { c } else { ' ' }).collect();
        out = format!("{}{blank}{}", out.get(..at).unwrap_or_default(), out.get(end..).unwrap_or_default());
    }
    out
}

/// Where what begins at `from` ends: after its `;` or its `{ … }`, or, for a field or an argument,
/// at the `,` or the closing bracket after it.
fn item_end(code: &str, from: usize) -> usize {
    let is_item = code.get(from..).unwrap_or_default().split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).is_some_and(|w| {
        matches!(w, "pub" | "fn" | "impl" | "struct" | "enum" | "use" | "mod" | "const" | "static" | "type" | "trait" | "let" | "unsafe")
    });
    let mut depth = 0usize;
    for (i, c) in code.get(from..).unwrap_or_default().char_indices() {
        let at = from + i;
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' if depth == 0 => return at,
            '}' if depth == 1 => return at + 1,
            '}' | ')' | ']' => depth -= 1,
            ';' if depth == 0 => return at + 1,
            ',' if depth == 0 && !is_item => return at,
            _ => {}
        }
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

/// A path as written, its line, and, in a `use`, the name it goes by in the file from there on.
struct Written<'a> {
    line: usize,
    path: Vec<&'a str>,
    used_as: Option<&'a str>,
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
                return out.push(Written { line, path, used_as });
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
            use_tree(&tokens, &mut i, &[], &mut out);
        } else if is_word(i - 1) && at(i) == "::" && (i < 2 || at(i - 2) != "::") {
            let mut path = vec![token];
            while at(i) == "::" && is_word(i + 1) {
                path.push(at(i + 1));
                i += 2;
            }
            out.push(Written { line, path, used_as: None });
        }
    }
    out
}

/// The engine's modules: what each is called, and its file.
type Modules = BTreeMap<Vec<String>, String>;

/// The whole path, from the root of the crate, of `path` as written in the module `here`; `None`
/// when it isn't the engine's.
fn whole(modules: &Modules, here: &[String], brought_in: &HashMap<&str, Vec<String>>, path: &[&str]) -> Option<Vec<String>> {
    let (first, rest) = path.split_first()?;
    let ups = path.iter().take_while(|w| **w == "super").count();
    let (mut out, rest) = match *first {
        "crate" => (Vec::new(), rest),
        "self" => (here.to_vec(), rest),
        "super" => (here.get(..here.len().saturating_sub(ups))?.to_vec(), path.get(ups..)?),
        name => {
            let child: Vec<String> = here.iter().cloned().chain([name.to_string()]).collect();
            (brought_in.get(name).cloned().or_else(|| modules.contains_key(&child).then_some(child))?, rest)
        }
    };
    out.extend(rest.iter().map(ToString::to_string));
    Some(out)
}

/// The names the file `file`, whose text is `text`, takes from the engine's other files: each with
/// the file it is in and the first line it is taken on.
fn names(modules: &Modules, file: &str, text: &str) -> BTreeMap<(String, String), usize> {
    let here = module_of(file);
    let code = without_tests(&code_only(text));
    let written = paths(&code);
    // The modules a `use` brought in, by the name they go by here.
    let mut brought_in = HashMap::new();
    for w in &written {
        if let Some(name) = w.used_as
            && let Some(path) = whole(modules, &here, &HashMap::new(), &w.path).filter(|path| modules.contains_key(path))
        {
            brought_in.insert(name, path);
        }
    }
    let mut out = BTreeMap::new();
    for w in &written {
        // The longest start of the path that is a module, and the word after it. (A module named
        // whole is no tie yet: what is then taken from it is.)
        let Some(path) = whole(modules, &here, &brought_in, &w.path).filter(|path| !modules.contains_key(path)) else { continue };
        let Some((n, of)) = (0..path.len()).rev().find_map(|n| Some((n, modules.get(path.get(..n)?)?))) else { continue };
        if of != file {
            out.entry((of.clone(), path.get(..=n).unwrap_or_default().join("::"))).or_insert(w.line);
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
        wrong.push(format!("{SRC}{file} is in no part: add it to the one it is about in PARTS (xtask/src/engine_parts.rs)"));
    }
    for part in PARTS {
        for file in part.files.iter().filter(|f| !files.iter().any(|(there, _)| there == *f)) {
            wrong.push(format!("{SRC}{file} is no longer there: take it out of PARTS (xtask/src/engine_parts.rs)"));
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
    let listed: Vec<&str> = list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let (new, gone) = problems(&found, &listed);
    let mut errors = Vec::new();
    if !new.is_empty() {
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
             Code that moved to another file takes its line in {LIST} along; otherwise the list only gets shorter.",
            new.join("\n  ")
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
