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
use crate::{CmdError, Part, Session, p};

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
    a.mime.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("message/rfc822"))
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

impl Session {
    /// The message attached at `index` of message `id`, read from its bytes. Refused for an
    /// attachment that isn't an attached message, and for one larger than
    /// [`MAX_ATTACHED_MESSAGE`].
    pub fn attached_message(&self, id: Id, index: usize) -> Result<Message, CmdError> {
        let m = self.mailbox.message(id).ok_or_else(|| failed!("no message with id {id}", id))?;
        let a = m.attachments.get(index).ok_or_else(|| failed!("the message has no attachment {index}", index))?;
        if !is_attached_message(a) {
            return Err(failed!("attachment {index} isn't an attached message", index));
        }
        let too_large = || failed!("the attached message is larger than {mb} MB", mb = MAX_ATTACHED_MESSAGE >> 20);
        if a.size() > MAX_ATTACHED_MESSAGE {
            return Err(too_large());
        }
        // (Read without `read_attachment`'s note of a calendar part's meeting: this is none.)
        let bytes = self.content(id, Part::Attachment(index))?;
        if bytes.len() > MAX_ATTACHED_MESSAGE {
            return Err(too_large());
        }
        Ok(mailcraft_mime_model::parse(&bytes))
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

/// What `mail.get` says of the files inside attachment `index` of `m`, when it is an attached
/// message: each with its `inner` number, name, type, size and whether it is shown in place
/// rather than listed. One that can't be read (too large, or its bytes aren't there) is said to
/// be `unread`, never listed as empty. `None` for an attachment of any other kind.
pub(crate) fn nested_json(s: &Session, m: &Message, index: usize) -> Option<Value> {
    if !m.attachments.get(index).is_some_and(is_attached_message) {
        return None;
    }
    Some(match s.attached_message(m.id, index) {
        Ok(inner) => {
            let listed: std::collections::BTreeSet<usize> = inner.listed_attachments().map(|(i, _)| i).collect();
            let files: Vec<Value> = inner
                .attachments
                .iter()
                .enumerate()
                .map(|(i, a)| json!({"inner": i, "name": a.name, "mime": a.mime, "size": a.size(), "inline": !listed.contains(&i)}))
                .collect();
            json!({"attachments": files})
        }
        Err(_) => json!({"unread": true}),
    })
}

/// The files Save All saves from the message attached at `index` of message `id`: each with its
/// number there, its name made safe, and its bytes.
pub(crate) fn files_to_save(s: &Session, id: Id, index: usize) -> Result<Vec<(usize, String, Arc<Vec<u8>>)>, CmdError> {
    let m = s.attached_message(id, index)?;
    Ok(m.listed_attachments().map(|(i, a)| (i, crate::opening::save_name(&a.name), a.data.clone())).collect())
}
