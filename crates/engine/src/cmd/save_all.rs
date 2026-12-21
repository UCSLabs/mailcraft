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
//!
//! With `index`, the files are those of the message attached there (#3026,
//! [`super::attached`]), each answered under its number in that message (`inner`).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::cmd::{bad, fail};
use crate::{CmdError, CmdResult, Session, p};

/// Most bytes handed back as `data` together (the files are base64 in one answer).
const MAX_DATA: usize = 64 << 20;
/// Most numbered names tried for one file before giving up on it.
const MAX_TRIES: u32 = 1000;

/// Reads the bytes of the file with a number, as [`Session::read_attachment`] does.
pub type Read<'a> = dyn FnMut(usize) -> Result<Arc<Vec<u8>>, CmdError> + 'a;

/// `mail.saveAllAttachments`.
pub(super) fn save_all(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id", "index", "path"])?;
    let id = p::id_strict(v, "id")?.or(s.reading()).ok_or_else(|| fail("select a message first"))?;
    let m = s.mailbox.message(id).ok_or_else(|| failed!("no message with id {id}", id))?;
    if v.get("index").is_some() {
        let index = p::u64(v, "index")
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("`index` is the number of an attached message, as `mail.get` lists it"))?;
        let files = super::attached::files_to_save(s, id, index)?;
        if files.is_empty() {
            return Err(fail("the attached message has no files to save"));
        }
        let listed: Vec<(usize, String)> = files.iter().map(|(inner, name, _)| (*inner, name.clone())).collect();
        let mut read = |inner: usize| {
            files
                .iter()
                .find(|(i, _, _)| *i == inner)
                .map(|(_, _, bytes)| bytes.clone())
                .ok_or_else(|| failed!("the attached message has no file {inner}", inner))
        };
        return save(v, &listed, "inner", &mut read);
    }
    let listed: Vec<(usize, String)> = m.listed_attachments().map(|(i, a)| (i, s.attachment_save_name(id, i, a))).collect();
    if listed.is_empty() {
        return Err(fail("the message has no attachments to save"));
    }
    save(v, &listed, "index", &mut |index| s.read_attachment(id, index))
}

/// The files `listed` names, read by `read`, into the folder `path` names or as `data`; each
/// answered with its number under `key`. Also the window's, for the files of a message it holds
/// in memory (#3112): the same safe names, numbering and refusal to write over a file.
pub fn save(v: &Value, listed: &[(usize, String)], key: &str, read: &mut Read) -> CmdResult {
    match v.get("path") {
        None | Some(Value::Null) => as_data(listed, key, read),
        Some(Value::String(folder)) if !folder.trim().is_empty() => into_folder(listed, key, folder, read),
        Some(_) => Err(bad("`path` is the folder to save the attachments in")),
    }
}

/// The files as base64 `data`, each under its safe name, numbered where two are the same.
fn as_data(listed: &[(usize, String)], key: &str, read: &mut Read) -> CmdResult {
    let mut taken: Vec<String> = Vec::new();
    let mut files = Vec::new();
    let mut total = 0usize;
    for (index, name) in listed {
        let bytes = read(*index)?;
        total = total.saturating_add(bytes.len());
        if total > MAX_DATA {
            return Err(failed!("the attachments are larger than {mb} MB together: save them in a folder", mb = MAX_DATA >> 20));
        }
        let name = free_name(name, |n| taken.iter().any(|t| t.eq_ignore_ascii_case(n))).ok_or_else(|| fail("too many files of one name"))?;
        taken.push(name.clone());
        files.push(json!({key: index, "name": name, "bytes": bytes.len(), "data": crate::cmd::base64_encode(&bytes)}));
    }
    Ok(json!({"saved": files.len(), "files": files}))
}

#[cfg(target_arch = "wasm32")]
fn into_folder(listed: &[(usize, String)], key: &str, _folder: &str, read: &mut Read) -> CmdResult {
    as_data(listed, key, read)
}

/// Each file written into `folder`, which must be there already, under a name nothing there has.
#[cfg(not(target_arch = "wasm32"))]
fn into_folder(listed: &[(usize, String)], key: &str, folder: &str, read: &mut Read) -> CmdResult {
    let dir = std::path::Path::new(folder);
    if !dir.is_dir() {
        return Err(fail(format!("{folder}: not a folder")));
    }
    let mut files = Vec::new();
    for (index, name) in listed {
        let bytes = read(*index)?;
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
                Err(e) => return Err(saved_so_far(&files, fail(format!("{}: {e}", path.display())))),
            }
        }
        let Some((saved, path)) = written else {
            return Err(saved_so_far(&files, failed!("{name} couldn't be saved: the folder has too many files of that name", name)));
        };
        files.push(json!({key: index, "name": saved, "path": path.to_string_lossy(), "bytes": bytes.len()}));
    }
    Ok(json!({"saved": files.len(), "path": folder, "files": files}))
}

/// The error, saying how many files were saved before it.
#[cfg(not(target_arch = "wasm32"))]
fn saved_so_far(files: &[Value], e: CmdError) -> CmdError {
    if files.is_empty() { e } else { fail(format!("{e} ({} saved before it)", files.len())) }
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
