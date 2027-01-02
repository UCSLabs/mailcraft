// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **Send warnings** in a session (#509): the questions `compose.send` asks before a message goes,
//! measured against the known correspondents and the owner's organisation that the sender
//! warnings gather (`crate::sender_warnings`). The rules are `mailcraft_model::send_warnings`.
//!
//! `compose.send` refuses a message with a warning unless it is told to send anyway
//! (`"confirmed": true`, as every question answered is) or to move the people outside the
//! organisation to Bcc first (`"moveToBcc": true`). The window asks the owner and says which; an
//! agent's send is asked about in the window, and an agent can't say either for itself.
//!
//! A message that says a file comes with it and has none (#3740) is a question for whoever is
//! at the window too, but no reason to refuse: a script, or the phone, sends it as it is.

use mailcraft_model::rich::{LINE_BREAK, Paragraph};
use mailcraft_model::send_warnings::{self, SendWarning};
use mailcraft_model::{Address, Attachment, Id, Signature, attachment_words, format_list};
use serde_json::Value;

use crate::cmd::compose::opens_original;
use crate::{BodyFormat, Compose, Session};

/// The parameter that sends a message with a warning anyway: the owner's yes.
pub const CONFIRMED: &str = "confirmed";
/// The parameter that moves the people outside the organisation from To and Cc to Bcc first.
pub const MOVE_TO_BCC: &str = "moveToBcc";

/// Whether `params` say `key` (`true`, and nothing else).
pub fn said(params: &Value, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool) == Some(true)
}

/// The recipient lines of a message being written, as typed, and the message it replies to or
/// forwards.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub original: Option<Id>,
}

impl Lines {
    /// Those of the current message being written.
    pub fn of(s: &Session) -> Option<Lines> {
        Lines::named(s, &Value::Null)
    }

    /// Those of the message being written that a call with `params` is for (its `compose`, else
    /// the current one).
    pub fn named(s: &Session, params: &Value) -> Option<Lines> {
        let c = s.compose_named(params)?;
        // A draft opened again knows its original by what it answers.
        let original = c.source.or_else(|| c.draft.and_then(|d| s.mailbox.message(d)).and_then(|d| d.answers.as_ref()).map(|a| a.message));
        Some(Lines { to: c.to.clone(), cc: c.cc.clone(), bcc: c.bcc.clone(), original })
    }
}

fn valid(line: &str) -> Vec<Address> {
    Address::parse_list(line).into_iter().filter(Address::is_valid).collect()
}

/// What of `c` is the owner's own: not the signature, not the original it answers or forwards.
fn own_paragraphs(c: &Compose) -> impl Iterator<Item = &Paragraph> {
    let all = c.body.text().paragraphs();
    all.iter().enumerate().take_while(|(i, p)| !opens_original(p, all.get(i + 1))).map(|(_, p)| p).filter(|p| !p.signature)
}

/// What a paragraph says, line by line, with each line of a table's cells.
fn lines_of(paragraph: &Paragraph) -> Vec<String> {
    let mut lines: Vec<String> = paragraph.text().split(LINE_BREAK).map(str::to_string).collect();
    for table in paragraph.runs.iter().filter_map(|run| run.table.as_deref()) {
        for (r, row) in table.rows().iter().enumerate() {
            let cells = (0..row.len()).filter_map(|cell| table.cell_text(r, cell));
            lines.extend(cells.flat_map(|text| text.lines().map(str::to_string).collect::<Vec<_>>()));
        }
    }
    lines
}

/// How many of the paragraphs `own` stand before one of `signatures` at their end: a draft opened
/// again has its signature as text like any other.
fn before_signature(own: &[&Paragraph], signatures: &[Signature]) -> usize {
    let said = |p: &Paragraph| Some(lines_of(p).join("\n").trim().to_string()).filter(|text| !text.is_empty());
    let written: Vec<(usize, String)> = own.iter().enumerate().filter_map(|(i, p)| Some((i, said(p)?))).collect();
    let at = signatures.iter().filter_map(|signature| {
        let lines: Vec<String> = signature.body().paragraphs().iter().filter_map(said).collect();
        let first = written.len().checked_sub(lines.len()).filter(|_| !lines.is_empty())?;
        let end = written.get(first..)?;
        end.iter().map(|(_, text)| text).eq(lines.iter()).then(|| end.first().map(|(i, _)| *i)).flatten()
    });
    at.min().unwrap_or(own.len())
}

/// What the owner wrote in `c`, line by line ([`lines_of`]), without the lines quoted with `>`.
fn own_lines(c: &Compose, signatures: &[Signature]) -> Vec<String> {
    let own: Vec<&Paragraph> = own_paragraphs(c).collect();
    let before = before_signature(&own, signatures);
    let mut lines: Vec<String> = own.into_iter().take(before).flat_map(lines_of).collect();
    lines.retain(|line| !line.trim_start().starts_with('>'));
    lines
}

/// Whether a file goes with `c`: one attached, or a picture the owner put in the text, as the
/// message goes out now (`attachments_of`). A picture the original shows in place isn't one; in a
/// forward in Plain Text, which shows none, it goes as a file.
fn has_file(c: &Compose) -> bool {
    let html = c.format == BodyFormat::Html;
    let shown = c.quote.as_ref().filter(|_| html).map(|q| mailcraft_model::shown::shown_ids(&q.html)).unwrap_or_default();
    let in_place = |a: &Attachment| a.inline && a.mime.starts_with("image/") && shown.may_show(&a.content_id);
    if c.attachments.iter().any(|a| !in_place(a)) {
        return true;
    }
    if !html && c.quote.as_ref().is_some_and(|q| q.forward && !q.pictures.is_empty()) {
        return true;
    }
    let goes = |id: u32| c.pictures.iter().any(|p| p.id == id) && (html || c.pictures_as_files.contains(&id));
    let of = |paragraph: &Paragraph| paragraph.runs.iter().filter_map(|run| run.picture).any(goes);
    match &c.original_pictures {
        // (The owner may put one of their own among the original's.)
        Some(theirs) => {
            let own = |p: &&Paragraph| !p.signature;
            c.body
                .text()
                .paragraphs()
                .iter()
                .filter(own)
                .flat_map(|p| &p.runs)
                .filter_map(|run| run.picture)
                .any(|id| !theirs.contains(&id) && goes(id))
        }
        None => own_paragraphs(c).any(of),
    }
}

impl Session {
    /// The send warnings of the message being written that `compose.send` with `params` would
    /// send (its `compose`, else the current one), as it would send it (`moveToBcc` moves
    /// first); none when that message isn't there.
    pub fn send_warnings(&mut self, params: &Value) -> Vec<SendWarning> {
        let Some(lines) = Lines::named(self, params) else { return Vec::new() };
        let lines = if said(params, MOVE_TO_BCC) { self.outsiders_to_bcc(&lines) } else { lines };
        let mut warnings = self.send_warnings_of(&lines);
        warnings.extend(self.missing_attachment(params));
        warnings
    }

    /// Whether the message being written that `params` name says a file comes with it and has none
    /// (#3740), while the owner wants to be asked (`file.options`).
    fn missing_attachment(&self, params: &Value) -> Option<SendWarning> {
        if !self.prefs.attachment_reminder {
            return None;
        }
        let c = self.compose_named(params)?;
        if has_file(c) {
            return None;
        }
        // (The subject of a reply or a forward is the original's.)
        let answers = c.source.is_some() || !c.in_reply_to.is_empty() || Lines::named(self, params).is_some_and(|l| l.original.is_some());
        let subject = (!answers).then_some(c.subject.as_str());
        let own = own_lines(c, &self.mailbox.signatures);
        let word = subject.into_iter().chain(own.iter().map(String::as_str)).find_map(attachment_words::mentioned)?;
        Some(SendWarning::MissingAttachment { word })
    }

    /// The send warnings of a message to `lines`, about its recipients.
    pub fn send_warnings_of(&mut self, lines: &Lines) -> Vec<SendWarning> {
        let facts = self.known_facts();
        let seen = lines.original.and_then(|id| self.mailbox.message(id)).map(send_warnings::seen_on).unwrap_or_default();
        send_warnings::check(&valid(&lines.to), &valid(&lines.cc), &valid(&lines.bcc), &facts, &seen)
    }

    /// `lines` with the people outside the organisation moved from To and Cc to Bcc, their names
    /// kept; what isn't an address stays where it was typed.
    pub fn outsiders_to_bcc(&mut self, lines: &Lines) -> Lines {
        let facts = self.known_facts();
        let (was_to, was_cc) = (Address::parse_list(&lines.to), Address::parse_list(&lines.cc));
        let (to, cc, bcc) = send_warnings::outsiders_to_bcc(&facts, &was_to, &was_cc, &Address::parse_list(&lines.bcc));
        // Nobody to move: the lines stay as they were typed.
        if to.len() == was_to.len() && cc.len() == was_cc.len() {
            return lines.clone();
        }
        Lines { to: format_list(&to), cc: format_list(&cc), bcc: format_list(&bcc), original: lines.original }
    }
}

/// `warnings` as data for a refusal: each one's kind and what it is about.
pub fn describe(warnings: &[SendWarning]) -> String {
    warnings
        .iter()
        .map(|w| match w {
            SendWarning::LookalikeRecipient { address, like } => format!("{} {address} (like {like})", w.kind()),
            SendWarning::Outsiders { count, domains, .. } => format!("{} ({count} at {domains} domains in To and Cc)", w.kind()),
            SendWarning::TooManyRecipients { checked } => format!("{} (only the first {checked} different ones were checked)", w.kind()),
            SendWarning::MissingAttachment { word } => format!("{} (it says \"{word}\")", w.kind()),
        })
        .collect::<Vec<_>>()
        .join("; ")
}
