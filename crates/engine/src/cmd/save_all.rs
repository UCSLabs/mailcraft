// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Save All Attachments: every file a message lists (not the pictures its text shows in place),
//! into a folder the owner picked, or handed back as `data` when no folder is named.
//!
//! The names are the sender's, and hostile: each is made safe as Save As makes one
//! ([`crate::opening::save_name`]: no folders of its own, no `..`, nothing hidden, no name Windows
//! keeps for a device), and nothing in the folder is ever written over: a name already taken
//! there, or by another file of the same message, gets a number (`report (2).pdf`), and each file
//! is created only if it isn't there yet.

use mailcraft_model::Id;
use serde_json::{Value, json};

use crate::cmd::{bad, fail};
use crate::{CmdError, CmdResult, Session, p};

/// Most bytes handed back as `data` together (the files are base64 in one answer).
const MAX_DATA: usize = 64 << 20;
/// Most numbered names tried for one file before giving up on it.
const MAX_TRIES: u32 = 1000;
/// What is said of a message past the reader's limits (#3139), as the window says it.
const CUT: &str = "The message has more parts than MailCraft reads: some files may be missing.";

/// `mail.saveAllAttachments`.
pub(super) fn save_all(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id", "path"])?;
    let id = p::id_strict(v, "id")?.or(s.reading()).ok_or_else(|| fail("select a message first"))?;
    let m = s.mailbox.message(id).ok_or_else(|| failed!("no message with id {id}", id))?;
    let listed: Vec<(usize, String)> = m.listed_attachments().map(|(i, a)| (i, crate::opening::save_name(&a.name))).collect();
    let cut = m.parts_cut;
    if listed.is_empty() {
        // None listed of a message cut short is not none (#3139).
        return Err(if cut { fail(CUT) } else { fail("the message has no attachments to save") });
    }
    let mut done = match v.get("path") {
        None | Some(Value::Null) => as_data(s, id, &listed),
        Some(Value::String(folder)) if !folder.trim().is_empty() => into_folder(s, id, &listed, folder, cut),
        Some(_) => Err(bad("`path` is the folder to save the attachments in")),
    }?;
    // What was read of a message past the reader's limits: said, so that nobody takes it for all (#3139).
    if let (true, Some(o)) = (cut, done.as_object_mut()) {
        o.insert("partsCut".into(), json!(true));
    }
    Ok(done)
}

/// The files as base64 `data`, each under its safe name, numbered where two are the same.
fn as_data(s: &mut Session, id: Id, listed: &[(usize, String)]) -> CmdResult {
    let mut taken: Vec<String> = Vec::new();
    let mut files = Vec::new();
    let mut total = 0usize;
    for (index, name) in listed {
        let bytes = s.read_attachment(id, *index)?;
        total = total.saturating_add(bytes.len());
        if total > MAX_DATA {
            return Err(failed!("the attachments are larger than {mb} MB together: save them in a folder", mb = MAX_DATA >> 20));
        }
        let name = free_name(name, |n| taken.iter().any(|t| t.eq_ignore_ascii_case(n))).ok_or_else(|| fail("too many files of one name"))?;
        taken.push(name.clone());
        files.push(json!({"index": index, "name": name, "bytes": bytes.len(), "data": crate::cmd::base64_encode(&bytes)}));
    }
    Ok(json!({"saved": files.len(), "files": files}))
}

#[cfg(target_arch = "wasm32")]
fn into_folder(s: &mut Session, id: Id, listed: &[(usize, String)], _folder: &str, _cut: bool) -> CmdResult {
    as_data(s, id, listed)
}

/// Each file written into `folder`, which must be there already, under a name nothing there has.
#[cfg(not(target_arch = "wasm32"))]
fn into_folder(s: &mut Session, id: Id, listed: &[(usize, String)], folder: &str, cut: bool) -> CmdResult {
    let dir = std::path::Path::new(folder);
    if !dir.is_dir() {
        return Err(fail(format!("{folder}: not a folder")));
    }
    let mut files = Vec::new();
    for (index, name) in listed {
        let bytes = s.read_attachment(id, *index)?;
        let mut written = None;
        for n in 1..=MAX_TRIES {
            let candidate = numbered(name, n);
            let path = dir.join(&candidate);
            // Created only if nothing is there: never over another file, nor through a link; and
            // from mail, so marked as a browser marks a download.
            match crate::mark::write_new_from_mail(&path, &bytes) {
                Ok(()) => {
                    written = Some((candidate, path));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(saved_so_far(files.len(), cut, fail(format!("{}: {e}", path.display())))),
            }
        }
        let Some((saved, path)) = written else {
            return Err(saved_so_far(files.len(), cut, failed!("{name} couldn't be saved: the folder has too many files of that name", name)));
        };
        files.push(json!({"index": index, "name": saved, "path": path.to_string_lossy(), "bytes": bytes.len()}));
    }
    Ok(json!({"saved": files.len(), "path": folder, "files": files}))
}

/// The error, saying how many files were saved before it, and that those weren't all when the
/// message was `cut` (#3139: saving again doesn't bring what wasn't read).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn saved_so_far(saved: usize, cut: bool, e: CmdError) -> CmdError {
    match (saved, cut) {
        (0, _) => e,
        (_, false) => fail(format!("{e} ({saved} saved before it)")),
        (_, true) => fail(format!("{e} ({saved} saved before it). {CUT}")),
    }
}

/// The first of `name`, `name (2)`, `name (3)`… that `taken` says isn't taken.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    (1..=MAX_TRIES).map(|n| numbered(name, n)).find(|n| !taken(n))
}

/// `name` the `n`th time: as it is the first time, then `stem (n).ext`.
pub fn numbered(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}
