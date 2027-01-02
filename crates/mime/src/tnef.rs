// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The TNEF stream Outlook wraps a message in (`winmail.dat`, `application/ms-tnef`,
//! [MS-OXTNEF]), opened as the parts of a message.

use std::sync::Arc;

use crate::message::Attachment;
use crate::{charset, media};

/// Largest stream opened: a larger one stays an attachment.
const MAX_BYTES: usize = 64 * 1024 * 1024;

/// The media type of a stream with nothing left in it to open ([`mark_opened`]). Ours alone: a
/// part that says it is one is a stream like any other ([`is_stream`]), and it is written as
/// `application/ms-tnef`. (The type a stream comes with, marked inline by its sender, would look
/// the same as one opened.)
pub const OPENED: &str = "application/x-mailcraft-opened-tnef";

/// What a stream holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// The files attached inside, with the content ids the stream's HTML draws them by.
    pub files: Vec<Attachment>,
    pub text: Option<String>,
    /// As hostile as any message's.
    pub html: Option<String>,
    /// Whether it has formatted text at all, [`Opened::html`] or some that couldn't be read.
    pub rich: bool,
    /// Whether every attachment inside is among [`Opened::files`].
    pub whole: bool,
}

/// Whether a part of this name and type is a TNEF stream. (Never a signature's part, whatever it
/// is called: files taken out of it would be shown as the message's, and nobody signed them,
/// GHSA-fq73-px8r-vrp4.)
pub fn is_stream(name: &str, mime: &str) -> bool {
    matches!(mime, "application/ms-tnef" | "application/vnd.ms-tnef" | OPENED)
        || (name.eq_ignore_ascii_case("winmail.dat") && !crate::signed::is_signature_type(mime))
}

/// What the stream `data` holds; `None` when it is none that can be read.
pub fn open(data: &[u8]) -> Option<Opened> {
    if data.len() > MAX_BYTES || !mailcraft_tnef::is_tnef(data) {
        return None;
    }
    let found = mailcraft_tnef::read(data, &mailcraft_tnef::Limits::default()).ok()?;
    let whole = found.is_complete();
    let file = |file: mailcraft_tnef::File| {
        let name = file.name.unwrap_or_default();
        let mime = match file.mime_type.as_deref().map(media::safe_media_type) {
            Some(t) if t != "application/octet-stream" => t,
            _ => media::media_type_for(&name).to_string(),
        };
        let name = if name.is_empty() { media::default_name(&mime) } else { name };
        Attachment { name, mime, content_id: file.content_id.unwrap_or_default(), inline: false, data: Arc::new(file.data) }
    };
    Some(Opened {
        files: found.files.into_iter().map(file).collect(),
        text: found.body.map(|t| charset::unix_lines(&t)),
        rich: found.html.is_some() || found.other_rich_text,
        html: found.html.map(|h| charset::unix_lines(&h)),
        whole,
    })
}

/// Mark the attachment `a` as a stream with nothing left in it to open: inline, with no content
/// id. No other stream is, whatever its part said ([`crate::parse`]).
pub fn mark_opened(a: &mut Attachment) {
    a.mime = OPENED.into();
    a.content_id.clear();
    a.inline = true;
}
