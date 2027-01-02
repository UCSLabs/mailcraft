// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which words of the message being written a grammar check may be asked about (#954): only the
//! owner's own, the text above the signature, and never an original quoted in a reply or forward.
//! The check itself is a LanguageTool server on this computer, asked by a host with sockets
//! (`mailcraft_net::languagetool`); the engine does no I/O and builds for the browser.
//!
//! Where the owner's words end can't always be known for sure: an original quoted in the text (a
//! reply or forward in plain text, or Edit Original), a draft that wasn't saved here from text known
//! to be the owner's ([`own_text_of`]) or was changed since, a Resend without its original kept
//! apart, or a message made again whose signature isn't found in it. Then nothing at all is asked
//! about ([`Withheld`]), and the window says checking is paused. Words of the signature that came to
//! stand in the owner's paragraph (the break before it deleted) are still known as the signature's
//! ([`mailcraft_model::rich::Run::signature`]), and end the owner's. The text is the owner's: it is
//! never logged here.

use mailcraft_model::rich::{LINE_BREAK, OBJECT};
use mailcraft_model::{Message, OwnText};
use serde::{Deserialize, Serialize};

use crate::{Compose, ComposeMode, Session};

/// Most characters asked about at once: a long message is checked from its start, this far.
pub const MAX_CHARS: usize = 20_000;
/// Most bytes asked about at once, whatever the characters.
pub const MAX_BYTES: usize = 64 * 1024;

/// What may be asked about: the text, its positions the body's own (character `n` of it is
/// character `n` of the body, as `compose.select` and `compose.replaceText` count), and whether it
/// was cut short at [`MAX_CHARS`] or [`MAX_BYTES`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToCheck {
    pub text: String,
    pub cut: bool,
}

/// Why nothing of a message may be asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Withheld {
    /// An original is quoted in the text, as a reply or forward in plain text carries it.
    OriginalInText,
    /// Edit Original put the original into the text, or the text carries lines quoted with `>`:
    /// the owner's words and someone else's are one text.
    QuoteInText,
    /// Made again from a saved message whose signature isn't found in its text: where the owner's
    /// words end isn't known. One put in afterwards doesn't tell: the old one may be above it.
    SignatureUnmarked,
    /// Made again from a saved message that isn't known to hold the owner's words alone: an
    /// original may be in its text with nothing left to mark it (its opening line deleted before it
    /// was saved, or Edit Original), whatever signature is put in afterwards.
    OriginalNotApart,
}

/// What a draft being saved as `m` says of its text for when it is opened again: `None` unless the
/// text is known to be the owner's own. Only what is said here lets a check ask about a draft
/// opened again, so one saved in any other way, or from elsewhere, is never asked about.
pub(crate) fn own_text_of(s: &Session, c: &Compose, m: &Message) -> Option<OwnText> {
    let text = c.body.text();
    // (Words of a signature joined to the owner's aren't told from them in what is saved.)
    let joined = text.paragraphs().iter().flat_map(|p| &p.runs).any(|run| run.signature);
    if c.unsure.is_some() || joined || original_in(s, c).is_some() {
        return None;
    }
    Some(OwnText { signed: text.signature().is_some(), quoted: c.quote.is_some(), body: fingerprint(m)? })
}

/// Why nothing of the message made again from `m` may be asked about ([`Compose::unsure`]).
/// `apart`: its original is kept apart from its text; `marked`: its signature was found in it.
pub(crate) fn unsure_of(m: &Message, apart: bool, marked: bool) -> Option<Withheld> {
    let signed = if m.draft {
        match m.own_text {
            Some(own) if fingerprint(m) == Some(own.body) && (apart || !own.quoted) => own.signed,
            _ => return Some(Withheld::OriginalNotApart),
        }
    } else if apart {
        // (A sent message doesn't say whether it was signed.)
        true
    } else {
        return Some(Withheld::OriginalNotApart);
    };
    (signed && !marked).then_some(Withheld::SignatureUnmarked)
}

/// The body of `m` in a number: a draft whose body was changed since (by its server, say) has
/// another.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fingerprint(m: &Message) -> Option<u64> {
    let mut bytes = Vec::with_capacity(m.body.text.len().saturating_add(m.body.html.as_ref().map_or(0, String::len)).saturating_add(1));
    bytes.extend_from_slice(m.body.text.as_bytes());
    if let Some(html) = &m.body.html {
        // (Never in UTF-8, so no text runs into the HTML.)
        bytes.push(0xff);
        bytes.extend_from_slice(html.as_bytes());
    }
    Some(crate::words::sha256(&bytes).iter().take(8).fold(0, |n, b| (n << 8) | u64::from(*b)))
}

/// None in the browser build, which asks no server: no draft of its is ever known to be the
/// owner's own.
#[cfg(target_arch = "wasm32")]
pub(crate) fn fingerprint(_: &Message) -> Option<u64> {
    None
}

/// Why the text of `c` holds an original, or may.
fn original_in(s: &Session, c: &Compose) -> Option<Withheld> {
    // (Marked when the original was put in, so that it stays withheld once its opening line is
    // deleted; while the message carries it apart, as when Edit Original was undone, it isn't in.)
    if let Some(why) = c.original_mixed_in.filter(|_| c.quote.is_none()) {
        return Some(why);
    }
    let answers = match c.mode {
        ComposeMode::Reply | ComposeMode::ReplyAll | ComposeMode::Forward => true,
        ComposeMode::Draft => crate::cmd::format::draft_continues_reply_or_forward(s, c),
        ComposeMode::New => false,
    };
    ((answers || c.reopened) && crate::cmd::compose::plain_quote_start(&c.body.plain()).is_some()).then_some(Withheld::OriginalInText)
}

/// Whether the first character of `line` that shows is a quote mark: a zero-width space or a
/// bidirectional mark before it, as text copied from a page can have, hides nothing from this.
fn quoted(line: &str) -> bool {
    mailcraft_names::incoming(line, 1).as_deref() == Some(">")
}

/// What of the message being written may be asked about: `Ok(None)` when there is nothing to ask
/// (no message, or no words yet), `Err` when none of it may be.
pub fn to_check(s: &Session) -> Result<Option<ToCheck>, Withheld> {
    match s.compose.as_ref() {
        Some(c) => to_check_in(s, c),
        None => Ok(None),
    }
}

/// [`to_check`] of `c`, one of the messages being written.
pub fn to_check_in(s: &Session, c: &Compose) -> Result<Option<ToCheck>, Withheld> {
    if let Some(why) = original_in(s, c).or(c.unsure) {
        return Err(why);
    }
    let paragraphs = c.body.text().paragraphs();
    let own = match paragraphs.iter().position(|p| p.signature) {
        Some(at) => paragraphs.get(..at).unwrap_or_default(),
        None => paragraphs,
    };
    // A line quoted with `>`, in any message: every line, those after a manual line break or
    // a paragraph separator (U+2029) inside a paragraph too.
    if own.iter().any(|p| p.text().split([LINE_BREAK, '\u{2029}']).any(quoted)) {
        return Err(Withheld::QuoteInText);
    }
    let mut out = String::new();
    let (mut chars, mut cut) = (0usize, false);
    'paragraphs: for (index, p) in own.iter().enumerate() {
        let separator = (index > 0).then_some('\n');
        // (Words of the signature joined to a paragraph of the owner's end them, as the signature does.)
        let runs = p.runs.iter().take_while(|run| !run.signature);
        for c in separator.into_iter().chain(runs.flat_map(|run| run.text.chars())) {
            if chars >= MAX_CHARS || out.len().saturating_add(c.len_utf8()) > MAX_BYTES {
                cut = true;
                break 'paragraphs;
            }
            // One character for one: a picture or a table is a space, a line break a new line.
            out.push(match c {
                OBJECT => ' ',
                LINE_BREAK => '\n',
                '\n' => '\n',
                c if c.is_control() => ' ',
                c => c,
            });
            chars = chars.saturating_add(1);
        }
        if p.runs.iter().any(|run| run.signature) {
            break;
        }
    }
    if out.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(ToCheck { text: out, cut }))
}
