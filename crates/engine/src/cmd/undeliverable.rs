// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Addresses a mail server said don't exist, which recipient suggestions put last (#3178).
//!
//! A delivery report (RFC 3464) comes as mail with a `message/delivery-status` part. One that says
//! a recipient failed for good as unknown (status 5.1.1, or 5.1.10, Exchange's for the same) puts
//! that address after every other suggestion, until mail from it arrives after the report, or it is
//! written to after the report without another. (A message sent before the report came is no sign
//! that the address works: its own may still be on the way.)
//!
//! **A report can be forged** (RFC 3464 section 4.1). One counts only when it answers a message
//! that is in Sent Items, was addressed to the recipient it names and went out within a week of it
//! ([`REPORT_WITHIN`]); one in Junk E-mail never does. That still leaves everybody who saw the
//! message in that week, another of its recipients above all, free to say so of the people on it.
//! So nobody is hidden by a report: they are only last, and mail from them, or to them, puts them
//! back. Whether the report itself passed a sender check is not asked: such a forger writes from
//! an address of their own, which passes, and a real report often fails, as few servers sign one.
//!
//! Two limits, for so small an effect: what is in Sent Items is taken as sent by the owner, a file
//! they imported there too; and mail that puts an address back is taken by its From line, which can
//! be made up, as that only restores what would be suggested had there been no report.
//!
//! **Nothing is read from disk or kept for it:** the report's `In-Reply-To` is on the message,
//! and its status part is taken only when it is small enough to be in the mailbox file
//! ([`MAX_STATUS_PART`]), so the answer is the same before and after the mailbox is saved and
//! opened again. A report without `In-Reply-To` or `References`, or with a larger part, is not
//! counted.

use std::collections::{HashMap, HashSet};

use mailcraft_model::{FolderKind, Id, Message, is_valid_email};

use super::compose::for_each_sent_address;
use crate::Session;

/// The largest status part read: what stays in the mailbox file (`store::INLINE_MAX`), some five
/// recipients of a report.
pub(crate) const MAX_STATUS_PART: usize = 1024;

/// How far ahead of this computer's clock a report may have come, in seconds: one from later than
/// that isn't believed, as no mail could be later still.
const MAX_AHEAD: i64 = 24 * 3600;

/// How long after a message was sent (or, by clocks that differ, before) a report about it may
/// come and count, in seconds: a week. A server that can't reach the recipient's keeps trying for
/// some 4 to 5 days before it says so (RFC 5321 section 4.5.4.1), and one on the way may do the
/// same after it. A real report comes in that time; one about older mail is somebody's who kept it.
const REPORT_WITHIN: u64 = 7 * 24 * 3600;

/// The delivery reports of a mailbox: when each came and its status part, by the `Message-ID` of
/// the message it answers.
#[derive(Default)]
pub(crate) struct Reports<'a> {
    about: HashMap<&'a str, Vec<(i64, &'a [u8])>>,
    /// A report was left out for being dated too far ahead of the clock.
    pub(crate) ahead: bool,
}

impl<'a> Reports<'a> {
    /// Takes in `m`, mail that arrived, when it is a report. Its status part is not read yet: only
    /// one that answers a message the owner sent is.
    pub(crate) fn note(&mut self, m: &'a Message, now: i64) {
        let Some(part) = m.attachments.iter().find(|a| a.mime.eq_ignore_ascii_case("message/delivery-status")) else { return };
        let at = crate::list::when(m);
        let about = if m.in_reply_to.is_empty() { m.references.last().map_or("", String::as_str) } else { m.in_reply_to.as_str() };
        if about.is_empty() || part.size() > MAX_STATUS_PART {
            return;
        }
        if at > now.saturating_add(MAX_AHEAD) {
            self.ahead = true;
            return;
        }
        self.about.entry(about).or_default().push((at, part.data.as_slice()));
    }

    /// The addresses to put last, in lower case. One pass over the messages when a report came,
    /// and another when one answers a message in Sent Items; each report is read once at most.
    pub(crate) fn unknown(mut self, s: &Session, junk: &HashSet<Id>, outgoing: &HashSet<Id>) -> HashSet<String> {
        if self.about.is_empty() {
            return HashSet::new();
        }
        let sent: HashSet<Id> = s.mailbox.folders.iter().filter(|f| f.kind == FolderKind::Sent).map(|f| f.id).collect();
        // By the address reported as unknown, when the latest report about each message sent came.
        let mut by_address: HashMap<String, HashMap<&str, i64>> = HashMap::new();
        for m in s.mailbox.messages.values().filter(|m| !m.draft && sent.contains(&m.folder)) {
            let Some((about, reports)) = self.about.remove_entry(m.message_id.as_str()) else { continue };
            for (at, part) in reports.into_iter().filter(|(at, _)| at.abs_diff(m.date) <= REPORT_WITHIN) {
                for address in unknown_recipients(part) {
                    raise(by_address.entry(address).or_default(), about, at);
                }
            }
        }
        if by_address.is_empty() {
            return HashSet::new();
        }
        // By address: the latest report that counts, and the latest sign that it works after all.
        let mut reported: HashMap<&str, i64> = HashMap::new();
        let mut works: HashMap<&str, i64> = HashMap::new();
        for m in s.mailbox.messages.values() {
            if m.draft || junk.contains(&m.folder) {
                continue;
            }
            if sent.contains(&m.folder) {
                for_each_sent_address(m, |lower| {
                    let Some((address, about)) = by_address.get_key_value(lower) else { return };
                    // The message that failed is no sign that the address works, whatever the
                    // clocks of the two computers say.
                    match about.get(m.message_id.as_str()) {
                        Some(at) => raise(&mut reported, address, *at),
                        None => raise(&mut works, address, m.date),
                    }
                });
            } else if !outgoing.contains(&m.folder)
                && let Some((address, _)) = by_address.get_key_value(&m.from.email.trim().to_lowercase())
            {
                raise(&mut works, address, crate::list::when(m));
            }
        }
        reported.into_iter().filter(|(address, at)| works.get(address).is_none_or(|w| w <= at)).map(|(address, _)| address.to_string()).collect()
    }
}

fn raise<'k>(of: &mut HashMap<&'k str, i64>, address: &'k str, at: i64) {
    let latest = of.entry(address).or_insert(at);
    *latest = (*latest).max(at);
}

/// The recipients, in lower case, that a `message/delivery-status` part says failed for good as
/// unknown: its fields come in groups with an empty line between them, the first about the whole
/// message and one for each recipient after it (RFC 3464 section 2.1). A field given twice in a
/// group is the first; `Original-Recipient` is not read, for it is the address in the last hop's
/// answer that doesn't exist.
pub(crate) fn unknown_recipients(part: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(part);
    let mut found: Vec<String> = Vec::new();
    let mut group = Group::default();
    // An empty line after the last ends the last group.
    for line in text.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            if let Some(address) = std::mem::take(&mut group).unknown()
                && !found.contains(&address)
            {
                found.push(address);
            }
        } else {
            group.line(line);
        }
    }
    found
}

/// The fields of one group that are read, as they came.
#[derive(Default)]
struct Group {
    recipient: Option<String>,
    action: Option<String>,
    status: Option<String>,
    /// The field the last line was of, which a line that starts with a space goes on with.
    last: Option<Field>,
}

#[derive(Clone, Copy)]
enum Field {
    Recipient,
    Action,
    Status,
}

impl Group {
    fn slot(&mut self, field: Field) -> &mut Option<String> {
        match field {
            Field::Recipient => &mut self.recipient,
            Field::Action => &mut self.action,
            Field::Status => &mut self.status,
        }
    }

    fn line(&mut self, line: &str) {
        if line.starts_with([' ', '\t']) {
            if let Some(field) = self.last
                && let Some(value) = self.slot(field)
            {
                value.push(' ');
                value.push_str(line.trim());
            }
            return;
        }
        self.last = None;
        let Some((name, value)) = line.split_once(':') else { return };
        let field = match name.trim().to_ascii_lowercase().as_str() {
            "final-recipient" => Field::Recipient,
            "action" => Field::Action,
            "status" => Field::Status,
            _ => return,
        };
        let slot = self.slot(field);
        if slot.is_none() {
            *slot = Some(value.trim().to_string());
            self.last = Some(field);
        }
    }

    /// The recipient, when the group says it failed as unknown.
    fn unknown(self) -> Option<String> {
        // (A comment may follow either word: `5.1.1 (bad destination mailbox)`.)
        let word = |value: Option<String>| {
            value.and_then(|v| v.trim_start().split([' ', '\t', '(']).next().map(str::to_ascii_lowercase)).unwrap_or_default()
        };
        if word(self.action) != "failed" || !matches!(word(self.status).as_str(), "5.1.1" | "5.1.10") {
            return None;
        }
        let recipient = self.recipient?;
        let (kind, address) = recipient.split_once(';')?;
        let address = address.trim().trim_start_matches('<').trim_end_matches('>').trim();
        (kind.trim().eq_ignore_ascii_case("rfc822") && is_valid_email(address)).then(|| address.to_lowercase())
    }
}
