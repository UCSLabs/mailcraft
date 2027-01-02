// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The files of a message being written, measured by what the server it goes through said it takes
//! ([`mailcraft_model::send_limit`]).
//!
//! It only says what the window shows: nothing here stops a send or asks about one. The limit is
//! the word of the server the owner sends through; a recipient's server may take less, and nothing
//! here says otherwise. Where no limit is known, nothing is over it.

use std::sync::{Arc, Weak};

use mailcraft_model::digital_signature::SignatureFormat;
use mailcraft_model::send_limit::{SendLimit, SendLimits};
use mailcraft_model::{Attachment, Id, Message};

use super::encrypting::{Will, will_encrypt};
use crate::Session;
use crate::session::Compose;

/// Keep what the server of `account` said of how large a message it takes: what a server says, not
/// what the owner did, so no step of Undo. Nothing is changed by what was said of another server
/// than the one it sends through now, nor by the same word again. Whether it was news.
pub fn note(s: &mut Session, account: Id, said: SendLimit) -> bool {
    let news = s.mailbox.account_mut(account).is_ok_and(|a| a.learn_send_limit(said));
    if news {
        s.mailbox_changed();
    }
    news
}

/// A size that is more than the server takes, both in octets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Over {
    pub size: u64,
    pub limit: u64,
    /// Whether the size is of the files as they are, as a limit on them alone counts them; else it
    /// is what they come to as they are sent.
    pub raw: bool,
}

impl Over {
    /// `size`, as it is sent, against `limit`: one that is exactly the limit is taken.
    fn of(size: u64, limit: Option<u64>) -> Option<Over> {
        limit.filter(|limit| size > *limit).map(|limit| Over { size, limit, raw: false })
    }

    /// The same of the size of files as they are, against a limit on them alone.
    fn of_files(size: u64, limit: Option<u64>) -> Option<Over> {
        Over::of(size, limit).map(|over| Over { raw: true, ..over })
    }
}

/// What of a message being written is more than the server it goes through takes ([`over_limit`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverLimit {
    /// Each of its files, in their order: over by itself, whatever goes with it.
    pub files: Vec<Option<Over>>,
    /// The whole message, while it would be over without the files that are over by themselves:
    /// removing those alone doesn't mend it.
    pub together: Option<Over>,
}

/// How large each file was found to be as it is sent, so that a large attached message is read
/// through once and not at every letter typed. It keeps no file in memory.
#[derive(Debug, Default)]
pub struct FileSizes(Vec<FileSize>);

/// One of [`FileSizes`]: a file, and its size in a message that will be signed or Encrypted, or
/// won't (`signing`: both are written so that no server on the way changes them).
#[derive(Debug)]
struct FileSize {
    data: Weak<Vec<u8>>,
    mime: String,
    signing: bool,
    size: u64,
}

impl FileSizes {
    fn of(&mut self, file: &Attachment, signing: bool) -> u64 {
        let known = |k: &&FileSize| std::ptr::eq(k.data.as_ptr(), Arc::as_ptr(&file.data)) && k.mime == file.mime && k.signing == signing;
        // (A file that is not in memory is measured by its length alone: nothing to read through.)
        if let Some(known) = self.0.iter().find(known).filter(|_| !file.data.is_empty()) {
            return known.size;
        }
        let size = mailcraft_mime::attachment_content_size(&file.mime, &file.data, file.size() as u64, signing);
        if !file.data.is_empty() {
            self.0.push(FileSize { data: Arc::downgrade(&file.data), mime: file.mime.clone(), signing, size });
        }
        size
    }

    /// Forget the files nothing holds any more.
    fn tidy(&mut self) {
        self.0.retain(|known| known.data.strong_count() > 0);
    }
}

/// How many octets `message` is as it is sent: written without its files' bytes, which are counted
/// as they will be encoded; with `signing` in the form a signature and Encrypt are made over, with
/// the header fields it has as it goes.
fn sent_size(message: Message, sizes: &mut FileSizes, signing: bool) -> u64 {
    let mut files = 0u64;
    let attachments = message.attachments.into_iter().map(|a| {
        // (An invitation's calendar is written as a form of the text, by what is in it.)
        if a.inline && a.is_calendar() {
            return a;
        }
        files = files.saturating_add(sizes.of(&a, signing));
        Attachment { data: Arc::default(), kept: None, ..a }
    });
    let attachments = attachments.collect();
    let rest = Message { attachments, ..message };
    let offset_minutes = mailcraft_time::local_offset_minutes(rest.date);
    let written = mailcraft_mime_model::write_to_send(&rest, &mailcraft_mime::WriteOptions { include_bcc: false, offset_minutes });
    let rest = if signing {
        let fields = written.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
        fields.saturating_add(mailcraft_mime_model::signable(&rest).len())
    } else {
        written.len()
    };
    files.saturating_add(rest as u64)
}

/// How many octets a message of `size` is once it is Encrypted, to 1% and a few KB: base64 once
/// more, whole; in OpenPGP's armour the lines are shorter.
pub fn encrypted_size(format: SignatureFormat, size: u64) -> u64 {
    let encoded = mailcraft_mime::base64_size(size);
    match format {
        SignatureFormat::Smime => encoded,
        SignatureFormat::OpenPgp => encoded.saturating_add(size / 150),
    }
}

/// What of `c` is more than the server it goes through takes. Nothing while no limit is known, and
/// nothing is worked out then, nor for a message without files.
///
/// The size is what [`mailcraft_mime_model::write_to_send`] makes of the message, to a few octets.
/// A Digital signature is not counted (a few KB), and what Encrypt makes of it is worked out from
/// the size it has before (within 1% and a few KB).
pub fn over_limit(s: &Session, c: &Compose, sizes: &mut FileSizes) -> OverLimit {
    let none = || OverLimit { files: vec![None; c.attachments.len()], together: None };
    let account = s.mailbox.account(c.account).or(s.mailbox.default_account()).map(|a| a.id).unwrap_or_default();
    let limits = s.mailbox.send_limits(account);
    if c.attachments.is_empty() || limits == SendLimits::default() {
        return none();
    }
    let Some(message) = super::compose::to_measure(s, c) else { return none() };
    sizes.tidy();
    let encrypted = match will_encrypt(s, c) {
        Will::Encrypted { to, .. } => Some(to.format),
        _ => None,
    };
    // (An attached message may have to go in base64 then, and text as quoted-printable: Encrypt takes
    // the message in the same form a signature does.)
    let signing = encrypted.is_some() || s.mailbox.account(account).is_some_and(|a| a.signing.signs(c.sign));
    let sent = |size: u64| encrypted.map_or(size, |format| encrypted_size(format, size));
    // (What a server says of files is of files it can see: encrypted, there are none.)
    let files_limit = limits.attachments.filter(|_| encrypted.is_none());
    let each: Vec<(u64, u64)> = c.attachments.iter().map(|a| (sizes.of(a, signing), a.size() as u64)).collect();
    let files: Vec<Option<Over>> =
        each.iter().map(|(encoded, raw)| Over::of(sent(*encoded), limits.message).or_else(|| Over::of_files(*raw, files_limit))).collect();
    let raw_whole = message.attachments.iter().fold(0u64, |sum, a| sum.saturating_add(a.size() as u64));
    let whole = sent_size(message, sizes, signing);
    // Without the files that are marked themselves.
    let (mut encoded_out, mut raw_out) = (0u64, 0u64);
    for ((encoded, raw), _) in each.iter().zip(&files).filter(|(_, over)| over.is_some()) {
        (encoded_out, raw_out) = (encoded_out.saturating_add(*encoded), raw_out.saturating_add(*raw));
    }
    let still = |whole: u64, out: u64, limit: Option<u64>| Over::of(whole.saturating_sub(out), limit).is_some();
    let together = if still(sent(whole), sent(encoded_out), limits.message) {
        Over::of(sent(whole), limits.message)
    } else if still(raw_whole, raw_out, files_limit) {
        Over::of_files(raw_whole, files_limit)
    } else {
        None
    };
    OverLimit { files, together }
}
