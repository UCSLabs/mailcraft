// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Hearing of new mail the moment it arrives, on an Exchange server account: the notifications
//! of Exchange Web Services ([MS-OXWSNTIF]). The Inbox is subscribed to for `NewMailEvent` alone,
//! two ways:
//!
//! - **Streaming** (`Subscribe` with a `StreamingSubscriptionRequest`, then `GetStreamingEvents`,
//!   Exchange 2010 SP1 and later): one request that the server answers little by little, for up to
//!   [`STREAM_MINUTES`] minutes. It says `NewMailEvent` the moment mail comes, and `ConnectionStatus`
//!   `OK` now and then to say it is still there. [`StreamScan`] reads what has come so far.
//! - **Pull** (`Subscribe` with a `PullSubscriptionRequest`, then `GetEvents` now and then): for a
//!   server that has no streaming. An ordinary request and answer, so [`Client`](crate::Client)
//!   makes them.
//!
//! Nothing of a message passes through here: an event is "there is mail"; the account's
//! Send/Receive brings it. What the server sends is read as hostile as everything else it says:
//! one answer message is read at a time and no more than [`MAX_MESSAGE`] bytes of one are kept.

use crate::error::{Error, ResponseClass, ResponseCode};
use crate::reply::Reply;
use crate::soap::{Element, MESSAGES, TYPES};
use crate::xml::{self, Node};

/// How long the server is asked to keep a streaming request open, in minutes (it takes 1 to 30).
pub const STREAM_MINUTES: u32 = 29;
/// How long a pull subscription lives without being asked of, in minutes.
pub const PULL_MINUTES: u32 = 10;
/// The most bytes of one answer message that are kept while it comes.
pub const MAX_MESSAGE: usize = 256 * 1024;
/// The longest subscription id or watermark kept.
const MAX_ID: usize = 1024;

/// What a successful `Subscribe` gave.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Subscription {
    /// The id to ask for events with.
    pub id: String,
    /// Where a pull subscription goes on from (empty for a streaming one).
    pub watermark: String,
}

impl std::fmt::Debug for Subscription {
    // (An id is the server's to hand out and to honour: it is not for a log.)
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription").finish_non_exhaustive()
    }
}

/// `Subscribe` to the Inbox's new mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscribe {
    streaming: bool,
}

impl Subscribe {
    /// A streaming subscription.
    pub fn streaming() -> Self {
        Self { streaming: true }
    }

    /// A pull subscription.
    pub fn pull() -> Self {
        Self { streaming: false }
    }

    /// The operation as the schema has it: the Inbox by its distinguished name, `NewMailEvent`.
    pub fn element(&self) -> Element {
        let name = if self.streaming { "m:StreamingSubscriptionRequest" } else { "m:PullSubscriptionRequest" };
        let mut request = Element::new(name)
            .child(Element::new("t:FolderIds").child(Element::new("t:DistinguishedFolderId").attr("Id", "inbox")))
            .child(Element::new("t:EventTypes").child(Element::new("t:EventType").text("NewMailEvent")));
        if !self.streaming {
            request = request.child(Element::new("t:Timeout").text(&PULL_MINUTES.to_string()));
        }
        Element::new("m:Subscribe").child(request)
    }

    /// The subscription of the answer. A refusal is [`Error::Server`] (or [`Error::Busy`]).
    pub fn answer(&self, reply: &Reply) -> Result<Subscription, Error> {
        let messages = reply.messages("Subscribe")?;
        let node = messages.first().ok_or(Error::Unexpected)?.ok()?;
        let id = bounded(node.text_of("SubscriptionId"))?;
        let watermark = if self.streaming { String::new() } else { bounded(node.text_of("Watermark"))? };
        Ok(Subscription { id, watermark })
    }
}

fn bounded(text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_ID || text.chars().any(char::is_control) { Err(Error::Unexpected) } else { Ok(text.to_owned()) }
}

/// `Unsubscribe`: the server forgets a subscription at once, instead of keeping it until it
/// expires (a server counts the subscriptions of each user, and refuses more than it allows).
#[derive(Clone, PartialEq, Eq)]
pub struct Unsubscribe {
    id: String,
}

impl Unsubscribe {
    /// The request for `subscription`.
    pub fn new(subscription: &Subscription) -> Self {
        Self { id: subscription.id.clone() }
    }

    /// The operation as the schema has it. Its answer says nothing that matters: a subscription
    /// that was gone already is as good as one that was ended.
    pub fn element(&self) -> Element {
        Element::new("m:Unsubscribe").child(Element::new("m:SubscriptionId").text(&self.id))
    }
}

/// `GetStreamingEvents` of a subscription, to be answered little by little for [`STREAM_MINUTES`].
#[derive(Clone, PartialEq, Eq)]
pub struct GetStreamingEvents {
    id: String,
}

impl GetStreamingEvents {
    /// The request for `subscription`.
    pub fn new(subscription: &Subscription) -> Self {
        Self { id: subscription.id.clone() }
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        Element::new("m:GetStreamingEvents")
            .child(Element::new("m:SubscriptionIds").child(Element::new("t:SubscriptionId").text(&self.id)))
            .child(Element::new("m:ConnectionTimeout").text(&STREAM_MINUTES.to_string()))
    }
}

/// `GetEvents` of a pull subscription: what happened since `watermark`.
#[derive(Clone, PartialEq, Eq)]
pub struct GetEvents {
    id: String,
    watermark: String,
}

/// What a `GetEvents` said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Events {
    /// There is new mail.
    pub new_mail: bool,
    /// Where to go on from; empty when the answer gave none (the old one stands).
    pub watermark: String,
}

impl GetEvents {
    /// The request for `subscription`, from `watermark`.
    pub fn new(subscription: &Subscription) -> Self {
        Self { id: subscription.id.clone(), watermark: subscription.watermark.clone() }
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        Element::new("m:GetEvents").child(Element::new("m:SubscriptionId").text(&self.id)).child(Element::new("m:Watermark").text(&self.watermark))
    }

    /// What the answer says. A subscription the server no longer has is [`Error::Server`] with
    /// [`is_gone`] true of its code.
    pub fn answer(&self, reply: &Reply) -> Result<Events, Error> {
        let messages = reply.messages("GetEvents")?;
        let node = messages.first().ok_or(Error::Unexpected)?.ok()?;
        let mut out = Events::default();
        let Some(notification) = node.child_in(MESSAGES, "Notification") else { return Ok(out) };
        for event in &notification.children {
            if event.is(TYPES, "NewMailEvent") {
                out.new_mail = true;
            }
            if let Ok(mark) = bounded(event.text_of("Watermark")) {
                out.watermark = mark;
            }
        }
        Ok(out)
    }
}

/// Whether `code` says the server has no such subscription any more (it expired, or the server
/// was restarted): a new one is made.
pub fn is_gone(code: &ResponseCode) -> bool {
    matches!(code, ResponseCode::Other(name) if name == "ErrorInvalidSubscription" || name == "ErrorSubscriptionNotFound" || name == "ErrorSubscriptionUnsubscribed")
}

/// One thing a streaming answer said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// New mail came.
    NewMail,
    /// The connection is up (the server's `ConnectionStatus` `OK`).
    Alive,
    /// The server is closing the connection (its time is up): ask again.
    Over,
    /// The server has no such subscription: subscribe again.
    Gone,
    /// The server refused, with this code.
    Refused(ResponseCode),
    /// What the server said can't be read (or one message of it is too long): the answer is not
    /// to be trusted any further.
    Garbled,
}

/// Reads a streaming answer as it comes: whole response messages (`GetStreamingEventsResponseMessage`)
/// are taken from what has arrived, in the order they came, and what each says is told.
#[derive(Default)]
pub struct StreamScan {
    buf: Vec<u8>,
}

const OPEN: &[u8] = b"GetStreamingEventsResponseMessage";

impl StreamScan {
    /// A scan with nothing read yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes what arrived and says what the messages it completes say, in order. An answer that
    /// cannot be read, or a message that does not end within [`MAX_MESSAGE`], is [`Heard::Garbled`],
    /// after what was heard before it (a `NewMailEvent` that came with a bad message is not lost);
    /// nothing is read after that.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Heard> {
        self.buf.extend_from_slice(bytes);
        let mut heard = Vec::new();
        while let Some((from, to)) = self.next_message() {
            let fragment = self.buf.get(from..to).unwrap_or_default().to_vec();
            self.buf.drain(..to);
            match read_message(&fragment) {
                Ok(said) => heard.extend(said),
                Err(_) => {
                    self.buf.clear();
                    heard.push(Heard::Garbled);
                    return heard;
                }
            }
        }
        // What is left is the start of the next message, or the envelope around them: the part
        // before the first message's opening is dropped, so that it never counts as one.
        if self.buf.len() > MAX_MESSAGE {
            self.buf.clear();
            heard.push(Heard::Garbled);
        }
        heard
    }

    /// The first complete message in the buffer: where its opening tag starts and where its
    /// closing tag ends.
    fn next_message(&self) -> Option<(usize, usize)> {
        let open = find_tag(&self.buf, 0, false)?;
        let close = find_tag(&self.buf, open, true)?;
        let end = self.buf.get(close..)?.iter().position(|b| *b == b'>')?.checked_add(close)?.checked_add(1)?;
        Some((open, end))
    }
}

/// Where the next opening (or, with `closing`, closing) tag of a response message starts at or after `from`.
fn find_tag(buf: &[u8], from: usize, closing: bool) -> Option<usize> {
    let mut at = from;
    while let Some(found) = find(buf.get(at..)?, OPEN).map(|n| n + at) {
        // The tag starts at the `<` before the prefix (`<m:` or `</m:`).
        let tag_start = buf.get(..found)?.iter().rposition(|b| *b == b'<')?;
        let between = buf.get(tag_start..found)?;
        let is_closing = between.get(1) == Some(&b'/');
        // (An element that merely contains the name, such as `GetStreamingEventsResponse`, is
        // not it: the name must be followed by white space, `>` or `/`.)
        let after = buf.get(found + OPEN.len()).copied();
        let ends_name = matches!(after, Some(b' ' | b'>' | b'/' | b'\r' | b'\n' | b'\t'));
        if ends_name && is_closing == closing && !between.contains(&b' ') {
            return Some(tag_start);
        }
        at = found + OPEN.len();
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// What one complete response message says. Its prefixes are `m` and `t`, as Exchange writes them.
fn read_message(fragment: &[u8]) -> Result<Vec<Heard>, Error> {
    let mut document = Vec::with_capacity(fragment.len() + 160);
    document.extend_from_slice(format!("<x xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\">").as_bytes());
    document.extend_from_slice(fragment);
    document.extend_from_slice(b"</x>");
    let root = xml::parse(&document).map_err(|_| Error::Malformed)?;
    let message = root.child_in(MESSAGES, "GetStreamingEventsResponseMessage").ok_or(Error::Malformed)?;
    let class = message.attribute("ResponseClass").and_then(ResponseClass::from_name).ok_or(Error::Malformed)?;
    let code = ResponseCode::from_name(message.text_of("ResponseCode"));
    let mut heard = Vec::new();
    if class == ResponseClass::Error || code != ResponseCode::NoError {
        heard.push(if is_gone(&code) { Heard::Gone } else { Heard::Refused(code) });
        return Ok(heard);
    }
    if let Some(notifications) = message.child_in(MESSAGES, "Notifications")
        && notifications.children.iter().any(has_new_mail)
    {
        heard.push(Heard::NewMail);
    }
    match message.text_of("ConnectionStatus") {
        "Closed" => heard.push(Heard::Over),
        "OK" => heard.push(Heard::Alive),
        _ => {}
    }
    Ok(heard)
}

fn has_new_mail(notification: &Node) -> bool {
    notification.children.iter().any(|event| event.is(TYPES, "NewMailEvent"))
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
