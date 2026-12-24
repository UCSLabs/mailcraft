// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The files inside an attached message (#3026). A message forwarded as an attachment, or a
//! certified mail's `postacert.eml`, carries files of its own. The mailbox keeps the attached
//! message's bytes as it keeps any file's, and its files are read from them when asked for:
//! one level down, by number, never kept.
//!
//! The attached message is the sender's, and hostile: it is read by the same parser as any
//! message ([`mailcraft_mime_model::parse`], which never fails), at most
//! [`MAX_ATTACHED_MESSAGE`] bytes of it, and its files' names are made safe where they are
//! written ([`crate::opening::save_name`]), as an attachment's are. A file inside an attached
//! message inside it is reached as that message, saved as a file of its own.

use std::sync::Arc;

use mailcraft_model::{Attachment, Id, Message};
use serde_json::{Value, json};

use crate::cmd::bad;
use crate::{CmdError, CmdResult, Part, Session, p};

/// Most bytes of an attached message read to reach its files: as many as a message file the
/// window opens from disk.
pub const MAX_ATTACHED_MESSAGE: usize = 64 << 20;

/// One file inside an attached message, as it is listed: its number there (`inner`), its name
/// as the message gives it, its media type and its size in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedFile {
    pub inner: usize,
    pub name: String,
    pub mime: String,
    pub size: usize,
}

/// Whether `a` is an attached message (`message/rfc822`, whatever its letter case or parameters).
pub fn is_attached_message(a: &Attachment) -> bool {
    is_message_type(&a.mime)
}

/// Whether the media type `mime` is a message's (`message/rfc822`, whatever its letter case or
/// parameters).
pub fn is_message_type(mime: &str) -> bool {
    mime.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("message/rfc822"))
}

/// The name an attachment is saved under. An attached message is a message's file whatever its
/// own name says (#3112): its name, made safe, with `.eml` after it, so that one a sender named
/// by its subject alone (#2167) isn't saved as a file of no known kind. Any other file as
/// [`crate::opening::save_name`] makes its name.
pub fn saved_name(a: &Attachment) -> String {
    if !is_attached_message(a) {
        return crate::opening::save_name(&a.name);
    }
    message_save_name(&a.name)
}

/// An attached message's name `name`, made safe, with `.eml` after it (once): the name it is saved
/// under and shown by. (It is never handed to another program, so a comma in its subject stays.)
pub fn message_save_name(name: &str) -> String {
    let name = name.trim();
    let stem = match name.char_indices().rev().nth(3) {
        Some((at, _)) if name.get(at..).is_some_and(|ext| ext.eq_ignore_ascii_case(".eml")) => name.get(..at).unwrap_or(name),
        _ => name,
    };
    crate::opening::export_name_or(stem, "eml", "message")
}

/// `names`, the names a message's attached messages go by in the order it lists them, numbered
/// where two read alike, as Save All numbers the files it writes into one folder: the first keeps
/// its name, the next is `Site visit (2).eml`, then `(3)` (#3112; malard's version of it numbered
/// them too). Names that differ only in case read alike, as they do to a Mac's or a Windows PC's
/// folder. A number is never one another name already has.
pub fn numbered(names: &[String]) -> Vec<String> {
    let taken: std::collections::HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    names
        .iter()
        .map(|name| {
            if used.insert(name.to_lowercase()) {
                return name.clone();
            }
            // (Each name stops at most once per name before it, so this ends.)
            let mut n: usize = 2;
            loop {
                let candidate = with_number(name, n);
                let key = candidate.to_lowercase();
                if !taken.contains(&key) && used.insert(key) {
                    return candidate;
                }
                n = n.saturating_add(1);
                if n > names.len().saturating_add(2) {
                    return candidate;
                }
            }
        })
        .collect()
}

/// `name` with ` (n)` before its extension: `Site visit (2).eml`.
fn with_number(name: &str, n: usize) -> String {
    match name.rfind('.').filter(|at| *at > 0) {
        Some(at) => format!("{} ({n}){}", name.get(..at).unwrap_or(name), name.get(at..).unwrap_or("")),
        None => format!("{name} ({n})"),
    }
}

/// The names the files of `m`, a message held in memory (a message-file window's, #3112), are
/// saved under, by their index: [`saved_name`], and its attached messages [`numbered`].
pub fn held_save_names(m: &Message) -> Vec<(usize, String)> {
    save_names(m.listed_attachments().map(|(i, a)| (i, is_attached_message(a), saved_name(a))).collect())
}

/// `listed`, each file's index, whether it is an attached message and its own name, with the
/// attached messages' names [`numbered`] among themselves.
fn save_names(listed: Vec<(usize, bool, String)>) -> Vec<(usize, String)> {
    let messages: Vec<String> = listed.iter().filter(|(_, message, _)| *message).map(|(_, _, name)| name.clone()).collect();
    let mut numbered = numbered(&messages).into_iter();
    listed.into_iter().map(|(i, message, name)| (i, if message { numbered.next().unwrap_or(name) } else { name })).collect()
}

/// `inner` in `v`: the number of a file inside the attached message `index` names, when one is
/// named. Anything under it but a whole number (`null` too, which a look-up that found nothing
/// gives) is refused, never taken for the attached message itself.
pub fn inner_param(v: &Value) -> Result<Option<usize>, CmdError> {
    if v.get("inner").is_none() {
        return Ok(None);
    }
    p::u64(v, "inner")
        .and_then(|n| usize::try_from(n).ok())
        .map(Some)
        .ok_or_else(|| bad("`inner` is the number of a file inside the attached message, as `mail.get` lists it"))
}

/// The files `m` lists (not the pictures its text shows in place), as [`AttachedFile`]s.
fn listing(m: &Message) -> Vec<AttachedFile> {
    m.listed_attachments().map(|(inner, a)| AttachedFile { inner, name: a.name.clone(), mime: a.mime.clone(), size: a.size() }).collect()
}

#[cfg(test)]
thread_local! {
    /// How many times an attached message was asked to be read on this thread: a read of the
    /// message it is attached to asks for none (CodeRabbit on #3078).
    pub(crate) static OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Session {
    /// The name attachment `a`, number `index` of message `id`, is saved under and shown by:
    /// [`saved_name`], save that an attached message that came with no name of its own before
    /// #3112, still named `message.eml`, goes by its subject, and that two attached messages that
    /// read alike are [`numbered`].
    pub fn attachment_save_name(&self, id: Id, index: usize, a: &Attachment) -> String {
        if !is_attached_message(a) {
            return saved_name(a);
        }
        let listed = self.save_names(id);
        listed.into_iter().find(|(i, _)| *i == index).map(|(_, name)| name).unwrap_or_else(|| self.own_save_name(id, index, a))
    }

    /// The names the files message `id` lists are saved under, by their index
    /// ([`Session::attachment_save_name`]), each read once.
    pub fn save_names(&self, id: Id) -> Vec<(usize, String)> {
        let Some(m) = self.mailbox.message(id) else { return Vec::new() };
        save_names(m.listed_attachments().map(|(i, a)| (i, is_attached_message(a), self.own_save_name(id, i, a))).collect())
    }

    /// Attachment `a`'s own name, before any number.
    fn own_save_name(&self, id: Id, index: usize, a: &Attachment) -> String {
        if a.name == "message.eml"
            && is_attached_message(a)
            && let Some(name) = self.attached_message_name(id, index)
        {
            return message_save_name(&name);
        }
        saved_name(a)
    }

    /// The name the message attached at `index` of message `id` goes by, read from its bytes:
    /// its subject, as an attached message with no name of its own is named since #3112 (see
    /// [`mailcraft_mime::message_file_name`]). For one that came before, still named
    /// `message.eml`. `None` for any other attachment, one larger than [`MAX_ATTACHED_MESSAGE`],
    /// one whose bytes can't be read, and one with no subject.
    pub fn attached_message_name(&self, id: Id, index: usize) -> Option<String> {
        let a = self.mailbox.message(id)?.attachments.get(index)?;
        if !is_attached_message(a) || a.size() > MAX_ATTACHED_MESSAGE {
            return None;
        }
        let bytes = self.content(id, Part::Attachment(index)).ok()?;
        mailcraft_mime::message_file_name(&bytes)
    }

    /// The bytes of the message attached at `index` of message `id`. Refused for an attachment
    /// that isn't an attached message, and for one larger than [`MAX_ATTACHED_MESSAGE`].
    fn attached_bytes(&self, id: Id, index: usize) -> Result<Arc<Vec<u8>>, CmdError> {
        let m = self.mailbox.message(id).ok_or_else(|| failed!("no message with id {id}", id))?;
        let a = m.attachments.get(index).ok_or_else(|| failed!("the message has no attachment {index}", index))?;
        if !is_attached_message(a) {
            return Err(failed!("attachment {index} isn't an attached message", index));
        }
        if a.size() > MAX_ATTACHED_MESSAGE {
            return Err(too_large());
        }
        // (Read without `read_attachment`'s note of a calendar part's meeting: this is none.)
        let bytes = self.content(id, Part::Attachment(index))?;
        if bytes.len() > MAX_ATTACHED_MESSAGE {
            return Err(too_large());
        }
        Ok(bytes)
    }

    /// The message attached at `index` of message `id`, read from its bytes. Refused for an
    /// attachment that isn't an attached message, and for one larger than
    /// [`MAX_ATTACHED_MESSAGE`].
    pub fn attached_message(&self, id: Id, index: usize) -> Result<Message, CmdError> {
        #[cfg(test)]
        OPENED.with(|n| n.set(n.get() + 1));
        self.attached_bytes(id, index).map(|bytes| mailcraft_mime_model::parse(&bytes))
    }

    /// The message attached at `index` of message `id` as a message file is opened (#3112), to be
    /// shown in a window of its own: read as [`crate::io::parse_unfiled`] reads one, in no folder
    /// and filed nowhere, with its bytes. With `inner`, the message attached inside it at that
    /// number, read the same way. Refused for anything that isn't an attached message, and for
    /// one larger than [`MAX_ATTACHED_MESSAGE`].
    pub fn attached_message_file(&self, id: Id, index: usize, inner: Option<usize>) -> Result<(Message, Arc<Vec<u8>>), CmdError> {
        let Some(inner) = inner else { return message_file(self.attached_bytes(id, index)?) };
        let m = self.attached_message(id, index)?;
        let a = m.attachments.get(inner).ok_or_else(|| failed!("the attached message has no file {inner}", inner))?;
        if !is_attached_message(a) {
            return Err(failed!("file {inner} of the attached message isn't a message", inner));
        }
        message_file(a.data.clone())
    }

    /// The files the message attached at `index` of message `id` lists.
    pub fn attached_files(&self, id: Id, index: usize) -> Result<Vec<AttachedFile>, CmdError> {
        self.attached_message(id, index).map(|m| listing(&m))
    }

    /// File `inner` of the message attached at `index` of message `id`: its name as that
    /// message gives it (made safe by whoever writes it), and its bytes.
    pub fn attached_file(&self, id: Id, index: usize, inner: usize) -> Result<(String, Arc<Vec<u8>>), CmdError> {
        let m = self.attached_message(id, index)?;
        let a = m.attachments.get(inner).ok_or_else(|| failed!("the attached message has no file {inner}", inner))?;
        Ok((a.name.clone(), a.data.clone()))
    }
}

fn too_large() -> CmdError {
    failed!("the attached message is larger than {mb} MB", mb = MAX_ATTACHED_MESSAGE >> 20)
}

/// An attached message's `bytes` as a message file is opened (#3112): the message read as
/// [`crate::io::parse_unfiled`] reads one, in no folder and filed nowhere, and the bytes. Read as
/// a message whatever the attachment's own name says. Refused past [`MAX_ATTACHED_MESSAGE`].
pub fn message_file(bytes: Arc<Vec<u8>>) -> Result<(Message, Arc<Vec<u8>>), CmdError> {
    if bytes.len() > MAX_ATTACHED_MESSAGE {
        return Err(too_large());
    }
    let m = crate::io::parse_unfiled("message.eml", &bytes)?;
    Ok((m, bytes))
}

/// What `mail.get` with `index` answers (#3026): the files inside the message attached at `index`
/// of message `id`, each with its `inner` number, name, type, size and whether it is shown in
/// place rather than listed. Read only when asked: a read of the message marks an attached
/// message and never opens it, so a message with many costs no more to read than one with none
/// (benandez on #3078). Refused for an attachment that isn't an attached message, one larger than
/// [`MAX_ATTACHED_MESSAGE`] and one whose bytes aren't here, never listed as empty.
pub(crate) fn listing_json(s: &Session, id: Id, index: usize) -> CmdResult {
    let inner = s.attached_message(id, index)?;
    let listed: std::collections::BTreeSet<usize> = inner.listed_attachments().map(|(i, _)| i).collect();
    let files: Vec<Value> = inner
        .attachments
        .iter()
        .enumerate()
        .map(|(i, a)| json!({"inner": i, "name": a.name, "mime": a.mime, "size": a.size(), "inline": !listed.contains(&i)}))
        .collect();
    Ok(json!({"id": id, "index": index, "attachments": files}))
}

/// The files Save All saves from the message attached at `index` of message `id`: each with its
/// number there, its name made safe, and its bytes.
pub(crate) fn files_to_save(s: &Session, id: Id, index: usize) -> Result<Vec<(usize, String, Arc<Vec<u8>>)>, CmdError> {
    let m = s.attached_message(id, index)?;
    Ok(m.listed_attachments().map(|(i, a)| (i, crate::opening::save_name(&a.name), a.data.clone())).collect())
}
