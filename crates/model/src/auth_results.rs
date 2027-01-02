// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the account's own mail server says of a message's sender, read from the topmost
//! `Authentication-Results` header (RFC 8601): deeper ones only where a provider or a server the
//! owner named writes one per check.
//!
//! The receiving server puts its own on top; the ones below were written before, by whoever, and
//! a sender can write any of them. So the topmost one is read, and only when the server of the
//! account the message is in wrote it ([`own_results`]: a provider's that writes one on every
//! message, or one with the server's id above the hop at which it took the mail in, since a
//! server that writes none leaves a sender's on top); on Exchange Online, which writes more of
//! its own above it, the one with its id above the hop at which it took the mail in from the
//! internet ([`exchange_online_results`]). A server may write more than one, and one below the
//! topmost is read only where no sender can have put it: with the topmost's id above that same
//! hop ([`above_intake_with_id_of`]), or in the whole block a provider writes ([`own_block`]).
//! MailCraft makes no checks of its own (no DNS, no DKIM, no SPF): a server that says nothing
//! says nothing. Nor does anything count as a pass in a message some of whose header lines were
//! left out as it was read ([`Message::headers_cut`]): which of the rest the server wrote, and
//! whether a line left out said the sender failed, can't be told.
//!
//! An owner whose mail another server receives first (a mail filter) may name that server's
//! authserv-id for the account ([`Account::trusted_servers`]): then the topmost run of headers
//! under that id is read too, where its place says that server wrote it ([`named_run`]).
//!
//! Two answers come of it:
//!
//! - [`vouched`]: the server says the sender's domain passed DMARC, or, on Exchange Online, that
//!   the mail came from inside the owner's own organisation. What the window lets a remembered
//!   sender's pictures come by, and a sender's own picture.
//! - [`failed_check`]: the server says it failed DMARC, or, when the server gives no DMARC
//!   verdict at all, SPF for the sender's domain. A **sender warning**. Not when Exchange Online
//!   says it didn't enforce DMARC because the mail came through another service first
//!   (`compauth=none reason=905`), unless the sender is at the account's own domain.
//!
//! Everything is bounded: so many headers looked through, so many characters of the value, so
//! many clauses.

use crate::{Account, AccountKind, Id, Mailbox, Message, provider, sender_warnings};

/// How many of a message's headers are looked through for the server's verdict, and how many
/// clauses and characters of it are read.
pub(crate) const MAX_HEADERS_READ: usize = 2_000;
const MAX_TOKENS: usize = 200;
const MAX_HEADER_CHARS: usize = 4_000;
/// The most hops to the mailbox store looked past, above the one at which a server took mail in:
/// a store or two in a real system, and each is read whole. [`crate::headers::split`] keeps two
/// more than this above the topmost result, enough that what this reads is unchanged, and no more.
pub(crate) const MAX_DELIVERY_HOPS: usize = 8;
/// The header Exchange writes on every message it delivers, saying whether the sender signed in
/// inside the organisation (`Internal`) or came from outside (`Anonymous`).
pub const AUTH_AS: &str = "X-MS-Exchange-Organization-AuthAs";
/// Most [`AUTH_AS`] headers a message keeps (`mailcraft_mime` keeps them apart from its cap on
/// headers, so that a message padded with others can't push Exchange's own out): one with this
/// many may have had more.
pub const MAX_AUTH_AS: usize = 16;
/// Forget `m`'s [`AUTH_AS`] stamps and its `Authentication-Results` (and
/// `ARC-Authentication-Results`) as it goes onto another account's server by MailCraft's own
/// hand: they are the word of the server it came from, or a sender's own where no server removed
/// them, and no receiving server stamps a copy MailCraft puts there itself, so the copy would be
/// vouched for by them ([`internal`], [`vouched`]).
pub fn forget_stamps(m: &mut Message) {
    m.remove_header(AUTH_AS);
    m.remove_header(RESULTS);
    m.remove_header("ARC-Authentication-Results");
}

/// The header a receiving server writes its verdict in (RFC 8601).
const RESULTS: &str = "Authentication-Results";
/// The authserv-id Exchange Online writes its own `Authentication-Results` with.
const EXCHANGE_ONLINE_ID: &str = "mx.microsoft.com";
/// The names, under this, of the hosts at which Exchange Online takes mail in from the internet.
const EXCHANGE_ONLINE_EDGE: &str = ".mail.protection.outlook.com";
/// The header Exchange writes on every message it delivers, saying whether it came in from
/// outside (`Incoming`) or was sent inside the organisation (`Originating`). `mailcraft_mime`
/// keeps it apart from its cap on headers, as it does [`AUTH_AS`], at most [`MAX_AUTH_AS`] of them.
pub const DIRECTIONALITY: &str = "X-MS-Exchange-Organization-MessageDirectionality";

/// Longest address of a sender that is read, and the longest domain.
const MAX_SENDER_LEN: usize = 320;
const MAX_DOMAIN_LEN: usize = 253;

/// A sender's address as it is compared: ASCII lower case; `None` for what is no address.
pub fn sender(text: &str) -> Option<String> {
    let text = text.trim();
    // ASCII only, folded as ASCII: Unicode lower-casing maps some letters (the Kelvin sign) onto
    // ASCII ones, which would let a lookalike address stand for another.
    let plain = text.is_ascii() && text.len() <= MAX_SENDER_LEN && text.contains('@') && !text.chars().any(|c| c.is_whitespace() || c.is_control());
    (plain && text.len() >= 3).then(|| text.to_ascii_lowercase())
}

/// A domain as it is compared: what follows the `@` of an address (or the whole of `text`, with
/// or without an `@` in front), in ASCII lower case; `None` for what is no domain (a name with a
/// letter outside ASCII is written the way it goes over the wire, `xn--…`, to be one).
pub fn domain(text: &str) -> Option<String> {
    let text = text.trim();
    let name = text.rsplit_once('@').map_or(text, |(_, name)| name).trim_end_matches('.');
    let plain = !name.is_empty()
        && name.len() <= MAX_DOMAIN_LEN
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
        && !name.starts_with(['.', '-'])
        && !name.contains("..");
    plain.then(|| name.to_ascii_lowercase())
}

/// The authserv-id (RFC 8601) an `Authentication-Results` value starts with: the first word before
/// the first `;`, after comments, ignoring an optional version number. `None` when the value
/// starts with a result instead (as Exchange Online did before it wrote one), or the id is no host name.
pub(crate) fn authserv_id(value: &str) -> Option<String> {
    let first = first_word(value)?;
    if first.contains('=') { None } else { domain(&first) }
}

/// Whether an `Authentication-Results` value starts with a result (`spf=pass …`) and no
/// authserv-id, as Exchange Online writes it for consumer mailboxes and did for others before.
fn without_id(value: &str) -> bool {
    first_word(value).is_some_and(|first| first.contains('='))
}

/// The first word of a value before its first `;`, outside comments.
fn first_word(value: &str) -> Option<String> {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in value.chars().take(MAX_HEADER_CHARS) {
        match c {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => break,
            c if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain.split_whitespace().next().map(str::to_string)
}

/// The host a `Received` value says took the message in: the word after `by`, outside comments.
pub(crate) fn received_by(value: &str) -> Option<String> {
    let plain = outside_comments(value);
    let mut words = plain.split_whitespace();
    words.by_ref().find(|word| word.eq_ignore_ascii_case("by"))?;
    domain(words.next()?.trim_end_matches(';'))
}

/// The first [`MAX_HEADER_CHARS`] of `value` without what its comments say.
fn outside_comments(value: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in value.chars().take(MAX_HEADER_CHARS) {
        match c {
            '(' => {
                depth = depth.saturating_add(1);
                plain.push(' ');
            }
            ')' => {
                depth = depth.saturating_sub(1);
                plain.push(' ');
            }
            c if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
}

/// Whether a `Received` header's value is the hop at which Exchange Online took the mail in from
/// the internet ([`EXCHANGE_ONLINE_EDGE`]): such a hop stays on the message (`crate::headers`).
pub(crate) fn is_exchange_online_edge(value: &str) -> bool {
    received_by(value).is_some_and(|host| host.ends_with(EXCHANGE_ONLINE_EDGE))
}

/// The `Authentication-Results` headers Exchange Online wrote of `m` as it took it in from the
/// internet, its own first and the ones below it after: the topmost header with its authserv-id
/// ([`EXCHANGE_ONLINE_ID`]), or with none (it starts with a result), that lies above the topmost
/// `Received` by one of its edge hosts ([`EXCHANGE_ONLINE_EDGE`]): what is below that hop came
/// with the message, and anyone can write it. Its place is what makes it Exchange's, not its id.
/// For a verdict that vouches (`for_failure` false) Exchange must also say the mail came in from
/// outside (every [`DIRECTIONALITY`] header says `Incoming`, and there is one); a failure is read
/// without that word, since a forged one can only add a warning. `None` otherwise.
fn exchange_online_results(m: &Message, for_failure: bool) -> Option<Vec<&str>> {
    let headers: Vec<&(String, String)> = m.headers.iter().take(MAX_HEADERS_READ).collect();
    if !for_failure {
        let mut incoming = false;
        for (_, value) in headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case(DIRECTIONALITY)) {
            if !value.trim().eq_ignore_ascii_case("Incoming") {
                return None;
            }
            incoming = true;
        }
        if !incoming {
            return None;
        }
    }
    let edge = headers.iter().position(|(name, value)| name.eq_ignore_ascii_case("Received") && is_exchange_online_edge(value))?;
    let own = headers.get(..edge)?.iter().position(|(name, value)| {
        name.eq_ignore_ascii_case(RESULTS) && (without_id(value) || authserv_id(value).is_some_and(|id| id == EXCHANGE_ONLINE_ID))
    })?;
    Some(headers.get(own..)?.iter().filter(|(name, _)| name.eq_ignore_ascii_case(RESULTS)).map(|(_, value)| value.as_str()).collect())
}

/// Whether the topmost `Authentication-Results` value of a message, `value`, carries the id of a
/// provider that writes its own on every message it takes in, on top of any that came with it
/// (`provider::authserv_ids` of `account`'s IMAP host): its place says nothing more, since Gmail,
/// for one, writes it below the hop at which it took the mail in.
fn from_stamping_provider(account: &Account, value: &str) -> bool {
    let (Some(host), Some(id)) = (incoming_host(account), authserv_id(value)) else { return false };
    provider::authserv_ids(&host).contains(&id.as_str())
}

/// Whether `value` carries the id of `account`'s own server by its name alone: the IMAP host's
/// domain one label up, or a name under that. Such a server may write no verdict at all, and
/// then the topmost header is one the sender wrote with its id (RFC 8601, 7.1), so for a verdict
/// that vouches its place must say it is the server's too ([`above_intake`]).
fn from_own_domain(account: &Account, value: &str) -> bool {
    let (Some(host), Some(id)) = (incoming_host(account), authserv_id(value)) else { return false };
    under_parent(&host, &id)
}

/// Whether `id` is the domain `host` is one label below, or a name under that.
fn under_parent(host: &str, id: &str) -> bool {
    let Some((_, rest)) = host.split_once('.') else { return false };
    rest.split('.').count() >= 2 && !provider::is_public_suffix(rest) && (id == rest || id.strip_suffix(rest).is_some_and(|head| head.ends_with('.')))
}

/// Whether a `Received` value is a hop at a host of the domain of `account`'s own server (its IMAP
/// host itself, or a name of the domain one label up), read as strictly as it can be: whole, with one `by` in all of it, so
/// that a sender's HELO holding one makes no other server's hop pass for it.
fn is_accounts_hop(account: &Account, value: &str) -> bool {
    // (An address, whose last part is a number, is no domain that another could be under.)
    let named = |host: &String| !host.rsplit('.').next().unwrap_or_default().bytes().all(|b| b.is_ascii_digit());
    let Some(own) = incoming_host(account).filter(named) else { return false };
    value.chars().nth(MAX_HEADER_CHARS).is_none()
        && value.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ';')).filter(|word| word.eq_ignore_ascii_case("by")).count() == 1
        && received_by(value).is_some_and(|host| host == own || under_parent(&own, &host))
}

/// Whether the topmost `Authentication-Results` header of `m` lies above the hop at which the
/// receiving server took `m` in: the topmost `Received` that is not a hop to the mailbox store
/// ([`is_delivery_hop`]), with one there below it. Every `Received` is written on top of the ones
/// before it (RFC 5322, 3.6.7), so nothing a sender wrote lies above that hop. A server that
/// writes its verdict below it is not believed: its verdict can't be told from a sender's. This
/// rests on the server keeping its own hop: one that drops it and keeps only a hop to the store
/// can't be told from a message whose sender wrote the hop below (a server that drops every
/// `Received` as it takes mail in drops the sender's too, and its message has none to go by).
/// A hop at Exchange Online's edge ([`is_exchange_online_edge`]) is never that hop: the account
/// is not on Exchange Online (else [`exchange_online_results`] reads it), so a server of its own
/// behind that edge writes its hop above it, and a version before this one kept such a hop on
/// the message and put the server's own in the block, where nothing reads it. Past
/// [`MAX_DELIVERY_HOPS`] hops to the store nothing more is read: each is read whole. Mail this
/// version did not split ([`Message::hops_kept`]) is never believed: a version before may have
/// put the server's own hop in the block and left a sender's on the message (one too long for
/// its block, for one), and which it did can't be told.
fn above_intake(m: &Message) -> bool {
    if !m.hops_kept {
        return false;
    }
    let (mut seen, mut stores) = (false, 0usize);
    for (name, value) in m.headers.iter().take(MAX_HEADERS_READ) {
        if name.eq_ignore_ascii_case(RESULTS) {
            seen = true;
        } else if name.eq_ignore_ascii_case("Received") {
            if is_exchange_online_edge(value) {
                return false;
            }
            if !is_delivery_hop(value) {
                return seen;
            }
            stores = stores.saturating_add(1);
            if stores > MAX_DELIVERY_HOPS {
                return false;
            }
        }
    }
    false
}

/// The `Authentication-Results` headers of `m` under the authserv-id of `top`, its topmost, that
/// lie above the hop at which the server took the mail in ([`above_intake`]), the topmost first.
/// A server may run its checks one after the other, each writing a header of its own under the
/// one id: Mail.de writes the signatures in one and the DMARC verdict in the one below it
/// (#3252). Nothing a sender wrote lies above that hop. Where the hop isn't known, `top` alone.
/// With header lines left out the hop found may not be the server's ([`Message::headers_cut`]):
/// what is read here is then good for a failure only, and [`own_results`] lets no pass come of it.
fn above_intake_with_id_of<'a>(m: &'a Message, top: &'a str) -> Vec<&'a str> {
    let id = authserv_id(top);
    if id.is_none() || !above_intake(m) {
        return vec![top];
    }
    m.headers
        .iter()
        .take(MAX_HEADERS_READ)
        .take_while(|(name, value)| !name.eq_ignore_ascii_case("Received") || is_delivery_hop(value))
        .filter(|(name, value)| name.eq_ignore_ascii_case(RESULTS) && authserv_id(value) == id)
        .map(|(_, value)| value.as_str())
        .collect()
}

/// Whether a `Received` value is a hop to the mailbox store inside the receiving system, in the
/// one plain shape a store writes it: `from <host> [([<address>])] [(using …)] by <host> with
/// LMTP…` (RFC 2033; LMTPA, LMTPS, LMTPSA: RFC 3848), its only `by` and its only `with` outside
/// that comment (which holds no `by` either), read whole. The words up to `with` are the store's
/// own (a sender's HELO is one word and stands where a host does, and its envelope address comes
/// after), so no hop at which the mail came in from outside, which says `SMTP` or `ESMTP…` there,
/// is ever taken for one. A store that names its software there (Cyrus's `by store (Cyrus …)`) or
/// took the mail over a socket (`([unix socket])`) is not: its mail never vouches.
pub(crate) fn is_delivery_hop(value: &str) -> bool {
    if value.chars().nth(MAX_HEADER_CHARS).is_some() {
        return false;
    }
    let words: Vec<&str> = value.split_whitespace().collect();
    let host = |word: &str| !word.contains('@') && domain(word).is_some();
    let address = |word: &str| {
        word.strip_prefix("([")
            .and_then(|rest| rest.strip_suffix("])"))
            .is_some_and(|ip| !ip.is_empty() && ip.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':')))
    };
    let rest = match words.as_slice() {
        [from, name, ip, rest @ ..] if from.eq_ignore_ascii_case("from") && host(name) && address(ip) => rest,
        [from, name, rest @ ..] if from.eq_ignore_ascii_case("from") && host(name) => rest,
        _ => return false,
    };
    let head = words.len().saturating_sub(rest.len());
    // A store that took the mail over TLS may say so before `by` (`(using TLSv1.3 with cipher …
    // (256/256 bits))`): that comment, nested, is skipped whole.
    let mut tls = 0usize;
    if rest.first().is_some_and(|word| word.starts_with("(using")) {
        let mut depth = 0usize;
        for word in rest {
            tls = tls.saturating_add(1);
            for c in word.chars() {
                match c {
                    '(' => depth = depth.saturating_add(1),
                    ')' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            if depth == 0 {
                break;
            }
        }
        if depth > 0 {
            return false;
        }
    }
    let Some(rest) = rest.get(tls..) else { return false };
    let once = |keyword: &str| words.iter().take(head).chain(rest).filter(|word| word.eq_ignore_ascii_case(keyword)).count() == 1;
    // No TLS comment holds a `by`, a quote or an address: one that does was opened by a sender
    // (its HELO) to hide the server's own `by … with` and show its own, written further on. So
    // `by` is counted over every word, the comment's too.
    let comment = words.get(head..head.saturating_add(tls)).unwrap_or_default();
    comment.iter().all(|word| !word.contains(['"', '@', '<', '>']))
        && words.iter().filter(|word| word.eq_ignore_ascii_case("by")).count() == 1
        && once("by")
        && once("with")
        && matches!(rest, [by, name, with, protocol, ..] if by.eq_ignore_ascii_case("by") && host(name) && with.eq_ignore_ascii_case("with")
            && ["lmtp", "lmtpa", "lmtps", "lmtpsa"].contains(&protocol.trim_end_matches(';').to_ascii_lowercase().as_str()))
}

/// Whether `account`'s mail is on Exchange Online: a Microsoft account, or one whose IMAP host is
/// Microsoft's.
pub(crate) fn on_exchange_online(account: &Account) -> bool {
    account.kind == AccountKind::Microsoft || incoming_host(account).as_deref().is_some_and(provider::is_microsoft_imap_host)
}

/// `account`'s incoming server's host, in lower case and without a trailing dot.
fn incoming_host(account: &Account) -> Option<String> {
    account.incoming.as_ref().map(|server| server.host.trim().trim_end_matches('.').to_ascii_lowercase())
}

/// Who a message came to: the account, whose server's word on it is read, and the mailbox that is
/// in, whose owner's organisation may have more domains than the account's address says. What is
/// told to an owner asks with both ([`Mailbox::receiver`]).
#[derive(Clone, Copy, Default)]
pub struct Receiver<'a> {
    account: Option<&'a Account>,
    mailbox: Option<&'a Mailbox>,
}

/// An account by itself: its organisation is the one its address names.
impl<'a> From<Option<&'a Account>> for Receiver<'a> {
    fn from(account: Option<&'a Account>) -> Self {
        Receiver { account, mailbox: None }
    }
}

impl Mailbox {
    /// Who a message of account `id` came to, for [`vouched`], [`failed_check`] and [`summary`].
    pub fn receiver(&self, id: Id) -> Receiver<'_> {
        Receiver { account: self.account(id), mailbox: Some(self) }
    }
}

/// Whether Exchange Online says `m` came from inside the owner's own organisation: the account is
/// on Exchange Online and has its own domain (not a consumer one such as `outlook.com`), `m` is on
/// the server, every [`AUTH_AS`] header of it says `Internal` (there is at least one, and fewer
/// than [`MAX_AUTH_AS`]) and was read by this version ([`Message::fresh_stamps`]), and the sender's
/// domain is the account's or under it ([`judged_for`]). Exchange's header firewall removes that header from mail arriving from outside and Exchange
/// writes its own, so a sender can't write it; mail between colleagues gets no DMARC verdict (`dmarc=none`), and often no
/// `Authentication-Results` at all. The cross-tenant header is not read: the sending tenant
/// writes it, and it travels on to other organisations.
fn internal(account: Option<&Account>, m: &Message) -> bool {
    let Some(account) = account.filter(|account| on_exchange_online(account)) else { return false };
    let Some(own) = domain(&account.email).filter(|own| !provider::is_mail_provider(own)) else { return false };
    if !m.fresh_stamps || (m.uid == 0 && m.server.is_none()) {
        return false;
    }
    let mut stamps = 0usize;
    for value in m.header_values(AUTH_AS) {
        if !value.trim().eq_ignore_ascii_case("Internal") {
            return false;
        }
        stamps += 1;
    }
    // As many as are kept may mean one was left out, and it may have been Exchange's.
    (1..MAX_AUTH_AS).contains(&stamps)
        && sender(&m.from.email).and_then(|address| domain(&address)).is_some_and(|sender_domain| judged_for(&own, &sender_domain))
}

/// The clauses of an `Authentication-Results` value (RFC 8601), each as its words: split at the
/// `;` that is neither in a comment (nested, with `\` quoting) nor in a quoted string, a comment
/// being a gap between words and a quoted string staying whole inside its word. What a sender
/// can put into a value (a `reason="…"`, a `(comment)`) therefore stays inside its own word.
/// The words of a comment that is not nested and follows a clause's first word are kept too,
/// each with a `(` before it (`(p=NONE`), so that no property is ever read from one. A last
/// clause cut off at [`MAX_HEADER_CHARS`], or left inside a quoted string or a comment, is
/// dropped: its last word may be the start of a longer one (`header.d=shop.example` of
/// `shop.example.evil.example`). With the clauses comes whether the whole value was read: not
/// when it was cut off, left open, or longer than [`MAX_TOKENS`] clauses.
fn clauses(value: &str) -> (Vec<Vec<String>>, bool) {
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let mut comment = String::new();
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    let mut chars = value.chars();
    for c in chars.by_ref().take(MAX_HEADER_CHARS) {
        if escaped {
            escaped = false;
            if quoted {
                word.push(c);
            }
            continue;
        }
        match c {
            '\\' if depth > 0 || quoted => escaped = true,
            _ if depth > 0 => {
                if matches!(c, '(' | ')' | ' ' | '\t' | '\r' | '\n') {
                    if !comment.is_empty() && !words.is_empty() {
                        words.push(format!("({comment}"));
                    }
                    comment.clear();
                } else if depth == 1 {
                    comment.push(c);
                }
                match c {
                    '(' => depth = depth.saturating_add(1),
                    ')' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            '"' => {
                quoted = !quoted;
                word.push(c);
            }
            _ if quoted => word.push(c),
            '(' => {
                depth = 1;
                comment.clear();
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            ';' | ' ' | '\t' | '\r' | '\n' => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                if c == ';' {
                    out.push(std::mem::take(&mut words));
                    if out.len() >= MAX_TOKENS {
                        return (out, false);
                    }
                }
            }
            _ => word.push(c),
        }
    }
    if chars.next().is_some() || quoted || depth > 0 {
        return (out, false);
    }
    if !word.is_empty() {
        words.push(word);
    }
    out.push(words);
    (out, true)
}

/// The `Authentication-Results` headers of `m`, the server's own first, when `m` is on the server
/// (it has a UID there, or the server's own record of it: mail brought in from a file has the
/// file's word and nothing else) and the server of `account` wrote one: on Exchange Online the
/// one [`exchange_online_results`] finds, elsewhere the topmost, when it is the server's: the
/// receiving server puts its own on top, and the ones below were written before it. The topmost
/// is the server's when it carries the id of a provider that always writes one
/// ([`from_stamping_provider`]), or the server's own id ([`from_own_domain`]) and, for a verdict
/// that vouches (`for_failure` false), lies above the hop at which the server took the mail in
/// ([`above_intake`]); a failure is read without that, since a forged one can only add a
/// warning. `None` otherwise: nothing to go by. For a verdict that vouches there is nothing to
/// go by either in a message with header lines left out ([`Message::headers_cut`]), whichever way
/// the server is known: the line left out may be the server's own, or its hop. A failure is
/// still read, or a sender could be rid of the warning by padding the message.
fn own_results<'a>(account: Option<&Account>, m: &'a Message, for_failure: bool) -> Option<Vec<&'a str>> {
    if (m.uid == 0 && m.server.is_none()) || (m.headers_cut && !for_failure) {
        return None;
    }
    let account = account?;
    if on_exchange_online(account) {
        return exchange_online_results(m, for_failure);
    }
    let results: Vec<&str> = m.header_values(RESULTS).collect();
    let top = results.first()?;
    let own = from_stamping_provider(account, top) || (from_own_domain(account, top) && (for_failure || above_intake(m)));
    own.then_some(results)
}

/// The `Authentication-Results` headers of `m` the account's server wrote, the topmost first:
/// the topmost ([`own_results`]) and those directly below it that carry another id of the same
/// provider ([`provider::authserv_ids`]), each id once, and only when the block holds **every**
/// id of that provider.
///
/// A provider may write one header per check instead of one for all: iCloud writes `bimi`,
/// `arc`, `dmarc`, `dkim-verifier` and `spf` each under an id of its own, so the verdict that
/// matters (its `dmarc`) is never in the topmost one, and only the block says what one header
/// says elsewhere. A server known by its own domain alone is read by where its headers stand:
/// every one under the topmost's id above the hop at which it took the mail in
/// ([`above_intake_with_id_of`], #3252). The provider's headers stand together, but for the lines
/// it writes among them ([`crate::headers::RESULTS_ASIDE`]: iCloud's `X-DMARC-Policy` after its
/// `dmarc`, its `Received-SPF` before its `spf`, #2706), which the block is read past until its
/// last check, in mail split so that the line after them stays on the message
/// ([`Message::results_asides_kept`]).
/// The block ends at the first other header that is not one of them.
///
/// A sender can write headers of its own, and one of them below the server's would extend the
/// block if membership of an id were enough. So the block is read only when it is whole and in
/// the order the provider writes its checks in ([`provider::authserv_ids`]): the first header
/// carries the first id, the second the second, and a block that stops short or leaves an id out
/// says nothing at all (`None`): not even its topmost header is read, as one header under one of
/// the provider's ids at the top of mail the server stamped nothing on would otherwise vouch for
/// the sender (fail-closed). A provider of one id writes one header, which is the block. A
/// sender's header is placed after the server's
/// own, so it stands where an id already given or none at all is expected, and the block ends
/// before it: the check a sender would have added is not read, and what it would complete is not
/// a word of the server's.
fn provider_block<'a>(account: Option<&Account>, m: &'a Message, results: &[&'a str]) -> Option<Vec<&'a str>> {
    let top = results.first().copied()?;
    let ids = account.and_then(incoming_host).map(|host| provider::authserv_ids(&host)).unwrap_or_default();
    if ids.is_empty() {
        let exchange = account.is_some_and(on_exchange_online);
        return Some(if exchange { vec![top] } else { above_intake_with_id_of(m, top) });
    }
    // (Mail split by a version that may have put the line ending the server's run in the block:
    // the run can't be told from one a sender carried on, #2393.)
    if ids.len() > 1 && !m.results_ends_kept {
        return None;
    }
    let mut block: Vec<&str> = Vec::new();
    let mut next = 0usize;
    let mut last: Option<String> = None;
    for (name, value) in m.headers.iter().take(MAX_HEADERS_READ) {
        if !name.eq_ignore_ascii_case(RESULTS) {
            // A line the server writes among its results stands inside the run while a check is
            // still to come, in mail split so that the line after it is on the message too
            // (#2706); any other line ends the run.
            let aside = m.results_asides_kept && next < ids.len() && crate::headers::is_results_aside(name);
            if !block.is_empty() && !aside {
                break;
            }
            continue;
        }
        if block.is_empty() && value.as_str() != top {
            break;
        }
        let Some(id) = authserv_id(value) else { break };
        if !verdicts_its_id_names(&id, value) {
            break;
        }
        // One check may write more than one header (a DKIM verifier writes one for each
        // signature it checked); every other header must be the next id the provider writes,
        // so a sender's header cannot fill in a check the provider left out.
        if !last.as_ref().is_some_and(|last| last.eq_ignore_ascii_case(&id)) {
            let Some(expected) = ids.get(next) else { break };
            if !id.eq_ignore_ascii_case(expected) {
                break;
            }
            next = next.saturating_add(1);
        }
        last = Some(id);
        block.push(value.as_str());
    }
    if next == ids.len() {
        Some(block)
    } else if ids.len() == 1 {
        // A provider of one id writes one header for all its checks: the topmost is its word.
        Some(vec![top])
    } else {
        // A provider of several ids speaks only through its whole block: the topmost alone may be
        // a header a sender wrote under one of its ids on mail the server stamped nothing on.
        None
    }
}

/// The headers the verdict on `m` is read from: the account's own server's ([`provider_block`]),
/// or, when its are not the topmost, those of a server the owner named ([`named_run`]), and
/// whether it is that one.
fn own_block<'a>(account: Option<&Account>, m: &'a Message, for_failure: bool) -> Option<(Vec<&'a str>, bool)> {
    match own_results(account, m, for_failure) {
        Some(results) => Some((provider_block(account, m, &results)?, false)),
        None => Some((named_run(account, m, for_failure)?, true)),
    }
}

/// The `Authentication-Results` headers of `m` under a server the owner named for `account`
/// ([`Account::trusted_servers`]): the topmost one and those directly below it with the same
/// authserv-id (a server may write one per check), which the first line of anything else ends.
/// The id must be written as it was named ([`named_id`]), and a topmost header of the account's
/// own domain or provider is left to the rule for those. For a vouching verdict (`for_failure`
/// false) their place must be the named server's too ([`above_named_hop`]). `None` when nothing
/// is named, the topmost is another's, or the run or its place can't be told.
fn named_run<'a>(account: Option<&Account>, m: &'a Message, for_failure: bool) -> Option<Vec<&'a str>> {
    let account = account?;
    let named = account.trusted_servers();
    // A message some of whose header lines were left out as it was read ([`Message::headers_cut`]),
    // or whose run of results lost its end as the message was split (`!results_ends_kept`, as in
    // [`provider_block`]), never vouches, whichever way the server is known (as [`own_results`] has
    // it for the account's own): the line left out may be the named server's hop or its word that
    // the sender failed. A failure is still read from the named run's top, so neither padding a
    // message nor dropping the run's end takes a warning away.
    if (m.uid == 0 && m.server.is_none()) || named.is_empty() || ((!m.results_ends_kept || m.headers_cut) && !for_failure) {
        return None;
    }
    let headers = || m.headers.iter().take(MAX_HEADERS_READ);
    let first = headers().position(|(name, _)| name.eq_ignore_ascii_case(RESULTS))?;
    let (_, top) = headers().nth(first)?;
    if from_own_domain(account, top) || from_stamping_provider(account, top) {
        return None;
    }
    let id = named_id(top, &named)?;
    if !for_failure && !above_named_hop(account, m, first, id) {
        return None;
    }
    let run = headers().skip(first).take_while(|(name, value)| name.eq_ignore_ascii_case(RESULTS) && named_id(value, &named) == Some(id));
    Some(run.map(|(_, value)| value.as_str()).collect())
}

/// Whether the header at `first`, the topmost result of `m`, lies above the hop at which the
/// named server `id` took the mail in, so that no sender wrote it. Told by place, not by finding
/// that hop by its name, which a server may write another way than its id: everything a sender
/// wrote lies below the named server's hop, so above a sender's result there is that hop and the
/// one at which the account's own server took the mail in. A result is therefore believed only
/// with no more above it than one hop of the account's server ([`is_accounts_hop`]) and, above that,
/// hops to the mailbox store ([`is_delivery_hop`]): a second one, or one under any other name, may be the
/// named server's. And a hop by the named server must lie below it.
///
/// This rests on all the account's mail passing the named server (a sender who reaches the
/// account's server another way can write both lines), and on the account's server writing a hop
/// as it takes mail in, or the named server's hop not passing for one (a name of that server's
/// domain, or a hop to the store).
/// Only mail split with these hops kept says so ([`Message::results_hop_kept`]).
fn above_named_hop(account: &Account, m: &Message, first: usize, id: &str) -> bool {
    if !m.hops_kept || !m.results_hop_kept {
        return false;
    }
    let (mut stores, mut own) = (0usize, false);
    for (_, value) in m.headers.iter().take(first).filter(|(name, _)| name.eq_ignore_ascii_case("Received")) {
        if is_delivery_hop(value) {
            stores = stores.saturating_add(1);
            // (Mail goes to the store after the account's server took it in: a hop to one below that
            // server's is another's.)
            if own || stores > MAX_DELIVERY_HOPS {
                return false;
            }
        } else if own || !is_accounts_hop(account, value) {
            return false;
        } else {
            own = true;
        }
    }
    let mut below = m.headers.iter().take(MAX_HEADERS_READ).skip(first).filter(|(name, _)| name.eq_ignore_ascii_case("Received"));
    below.any(|(_, value)| received_by(value).as_deref() == Some(id))
}

/// The one of `named` the header `value` starts with, written as it is but for case and one final
/// dot: not an address (`x@name`), with no comment in it, and with nothing but a space or a tab
/// before it, though [`authserv_id`] may read the name in those too (a named server that removes
/// the headers claiming its name may leave them); and one [`authserv_id`] does read as that name,
/// so that both, and [`crate::headers::split`], go by the same header.
fn named_id<'a>(value: &str, named: &'a [String]) -> Option<&'a str> {
    let gap = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    let word = value.trim_start_matches(gap).split(|c: char| gap(c) || c == ';').next()?;
    let word = word.strip_suffix('.').unwrap_or(word);
    let read = authserv_id(value)?;
    // The name the owner would read (`word`) and the id the rest of the rule keys on (`read`, the
    // canonical `authserv_id`) must be the one named server, so a believed verdict can never rest on
    // the looser first-word reading alone.
    named.iter().map(String::as_str).find(|name| name.eq_ignore_ascii_case(word) && *name == read)
}

/// Whether a header under any server named for `account`, or one of its own server's, anywhere in
/// `m`, says DMARC failed: a named server's pass doesn't count then (a sender who got past one can
/// write another's).
fn dmarc_failed(account: Option<&Account>, m: &Message) -> bool {
    let Some(account) = account else { return false };
    let named = account.trusted_servers();
    m.header_values(RESULTS)
        .filter(|value| {
            from_own_domain(account, value) || from_stamping_provider(account, value) || authserv_id(value).is_some_and(|id| named.contains(&id))
        })
        .any(|value| {
            let (parsed, whole) = clauses(value);
            // A value too long to read whole may hide a `dmarc=fail` past the cut; fail closed so a
            // truncated trusted header cannot let a named run vouch ([`vouched`]).
            !whole || parsed.iter().any(|words| result(words).is_some_and(|(method, outcome)| method == "dmarc" && outcome == "fail"))
        })
}

/// Whether every clause of the header `value` is a check the authserv-id `id` names, so that a
/// header a sender wrote under a provider's id cannot pass for it: `dmarc.icloud.com` carries
/// `dmarc=…` and `dkim-verifier.icloud.com` carries `dkim=…`, and `comp-auth=pass` under
/// `spf.icloud.com` is nobody's verdict. A value too long to read whole names nothing.
pub(crate) fn verdicts_its_id_names(id: &str, value: &str) -> bool {
    let (parsed, whole) = clauses(value);
    // (The first clause is the id itself: a header that is only an id gives no verdict, #2393.
    // An empty clause, as a trailing `;` leaves, says nothing and is passed over.)
    let verdicts: Vec<&Vec<String>> = parsed.get(1..).unwrap_or_default().iter().filter(|words| !words.is_empty()).collect();
    whole
        && !verdicts.is_empty()
        && verdicts.iter().all(|words| {
            words.first().is_some_and(|result| {
                // (A method with no result after `=` gives no verdict.)
                let Some((method, _)) = result.split_once('=').filter(|(_, verdict)| !verdict.is_empty()) else { return false };
                let method = method.split('/').next().unwrap_or_default();
                id.get(..method.len()).is_some_and(|head| head.eq_ignore_ascii_case(method))
                    && id.as_bytes().get(method.len()).is_none_or(|next| matches!(next, b'-' | b'.'))
            })
        })
}

/// The value of the property `key` (`header.from`, `smtp.mailfrom`) in a clause's words, with any
/// quotes taken off.
fn property<'a>(words: &'a [String], key: &str) -> Option<&'a str> {
    words.iter().skip(1).find_map(|word| word.split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim_matches('"')))
}

/// The method and result a clause starts with (`dmarc`, `pass`), in lower case.
fn result(words: &[String]) -> Option<(String, String)> {
    let (method, result) = words.first()?.split_once('=')?;
    Some((method.to_ascii_lowercase(), result.to_ascii_lowercase()))
}

/// Whether the server that received `m` vouches that it came from the domain it says it did:
/// `m` is on the server and was read whole ([`Message::headers_cut`]); an `Authentication-Results`
/// header the server of the account `m` is in wrote ([`own_block`]) has a clause whose result is
/// `dmarc=pass` (or Exchange Online's `compauth=pass`) and that clause names the `header.from` it
/// judged, which is the sender's domain or one above it ([`judged_for`]), and no other header of
/// its says DMARC failed. When the server gave no DMARC verdict
/// ([`dmarc_verdict`]) in those headers or in another with the same authserv-id (a DMARC filter
/// may write its own beside a DKIM filter's), a clause whose result is `dkim=pass` counts
/// instead, by the signer's `header.d` (or, when the clause names none, the domain of its
/// `header.i`, which the verifier checks is `header.d` or under it: RFC 6376, 6.1.1) under the
/// same rule: a signature of the sender's domain that passes is what makes DMARC pass (RFC 7489,
/// 3.1.1 and 4.2). A verdict the server gave, `fail` included, is never overruled by a signature.
/// Only the clause's own words are read, not what a comment or quoted string in the header says.
/// A header the sender could have written is not read. The sender's address must be plain ASCII.
/// A server the owner named ([`named_run`]) vouches the same way, but not when any header under
/// the id of one, or any of the account's own server's, says DMARC failed ([`dmarc_failed`]).
/// Mail Exchange Online says came from inside the owner's own organisation ([`internal`]) is
/// vouched for too, unless the server says it failed its checks ([`failed_check`]).
pub fn vouched<'a>(to: impl Into<Receiver<'a>>, m: &Message) -> bool {
    let to = to.into();
    let account = to.account;
    if internal(account, m) {
        // An organisation's connector may call a partner's mail internal: the server's word wins,
        // and a word cut short, or a header line left out, may have hidden a failure.
        return !m.headers_cut
            && failed_check(to, m).is_none()
            && own_results(account, m, true).is_none_or(|results| results.first().is_none_or(|v| clauses(v).1));
    }
    let Some((block, named)) = own_block(account, m, false) else { return false };
    let Some(top) = block.first().copied() else { return false };
    // (Two of the server's headers that don't agree on DMARC: the failure counts. An SPF failure
    // in one beside a signature in another is no disagreement, as in one header: forwarded mail
    // looks so, and the signature is what makes DMARC pass.)
    if block.len() > 1 && matches!(failed_check(to, m), Some(Failed::Dmarc | Failed::DmarcPolicyNone)) {
        return false;
    }
    let Some(sender_domain) = sender(&m.from.email).and_then(|address| domain(&address)) else { return false };
    // A header below with an id of the provider's may be forged, but it can only take the
    // signature away — so a DMARC verdict of the server's own id is looked for below the block
    // too, even where the block does not reach (a provider of one id has a block of one header,
    // and a DMARC failure below it must still keep a DKIM pass from counting). So it is for a
    // named server's.
    let id = authserv_id(top);
    let others = if named { Some(m.header_values(RESULTS).collect()) } else { own_results(account, m, false) };
    let under_id: Vec<&str> = others.unwrap_or_default().into_iter().filter(|value| authserv_id(value) == id).collect();
    if named && dmarc_failed(account, m) {
        return false;
    }
    let verdict_given = block.iter().chain(&under_id).any(|value| dmarc_verdict(value));
    block.iter().any(|value| {
        // (What wasn't read of a value may be a failure: it vouches for nothing.)
        let (parsed, whole) = clauses(value);
        whole
            && parsed.iter().any(|words| {
                let Some(result) = words.first() else { return false };
                let names = |wanted: &str| words.iter().any(|word| word.split_once('=').is_some_and(|(key, _)| key.eq_ignore_ascii_case(wanted)));
                // A named server is believed on what it says of DMARC (the setter so promises): its
                // `compauth` is read only on the account's own placed block (`named` false), never from
                // a named non-Microsoft filter, where it is nobody's standard verdict and would grant
                // more than the owner delegated.
                let property = if result.eq_ignore_ascii_case("dmarc=pass") || (!named && result.eq_ignore_ascii_case("compauth=pass")) {
                    "header.from"
                } else if !verdict_given && result.eq_ignore_ascii_case("dkim=pass") {
                    if names("header.d") { "header.d" } else { "header.i" }
                } else {
                    return false;
                };
                words.iter().skip(1).any(|word| {
                    word.split_once('=').is_some_and(|(key, name)| {
                        key.eq_ignore_ascii_case(property) && domain(name.trim_matches('"')).is_some_and(|judged| judged_for(&judged, &sender_domain))
                    })
                })
            })
    })
}

/// The `Authentication-Results` headers the server of `account` gave its verdicts in: its topmost
/// own one ([`own_results`]), or, at a provider that writes one header per check (iCloud), its
/// whole block ([`own_block`], #2706), or, at a server known by its own domain, all it wrote above
/// its intake (#3252). Elsewhere a header below the topmost is not read. A server the owner named
/// ([`named_run`]) writes its whole run.
fn verdict_headers<'a>(account: Option<&Account>, m: &'a Message) -> Option<Vec<&'a str>> {
    let (block, named) = own_block(account, m, false)?;
    // (A provider of one id writes one header; a named server's whole run is read, #3252/#2198.)
    let one = !named && account.and_then(incoming_host).is_some_and(|host| provider::authserv_ids(&host).len() == 1);
    if !one { Some(block) } else { block.first().map(|top| vec![*top]) }
}

/// Like [`verdict_headers`], but only the account's own server's block, never a server the owner
/// named ([`named_run`]): for one-click unsubscribe (RFC 8058), which rests on the account's own
/// server having verified the list's signature, not on a filter's word about the sender.
fn own_verdict_headers<'a>(account: Option<&Account>, m: &'a Message) -> Option<Vec<&'a str>> {
    let (block, named) = own_block(account, m, false)?;
    if named {
        return None;
    }
    let one = account.and_then(incoming_host).is_some_and(|host| provider::authserv_ids(&host).len() == 1);
    if !one { Some(block) } else { block.first().map(|top| vec![*top]) }
}

/// The `dkim=pass` clauses of `headers`, each as its signer's domain (`header.d`, or the domain of
/// its `header.i`) and the start of the signature it is about (`header.b`, RFC 6008), when written.
fn dkim_from(headers: &[&str]) -> Vec<(String, Option<String>)> {
    let parsed: Vec<Vec<String>> = headers.iter().flat_map(|value| clauses(value).0).collect();
    parsed
        .iter()
        .filter(|words| words.first().is_some_and(|result| result.eq_ignore_ascii_case("dkim=pass")))
        .filter_map(|words| {
            let named = |wanted: &str| {
                words.iter().skip(1).find_map(|word| {
                    word.split_once('=').filter(|(key, _)| key.eq_ignore_ascii_case(wanted)).map(|(_, v)| v.trim_matches('"').to_string())
                })
            };
            let signer = named("header.d").or_else(|| named("header.i").and_then(|i| i.rsplit_once('@').map(|(_, d)| d.to_string())))?;
            Some((domain(&signer)?, named("header.b").filter(|b| !b.is_empty())))
        })
        .collect()
}

/// The DKIM signatures the account's own server (or a server the owner named) says passed: each
/// `dkim=pass` clause of the headers it gave its verdicts in ([`verdict_headers`]), read only from
/// values kept whole, since a pass in a value whose tail went unread may be taken back by it
/// ([`clauses`]). Empty when the server said nothing, or wrote no such clause. This is what the
/// summary shows.
pub(crate) fn dkim_passed(account: Option<&Account>, m: &Message) -> Vec<(String, Option<String>)> {
    verdict_headers(account, m)
        .map(|headers| dkim_from(&headers.into_iter().filter(|value| clauses(value).1).collect::<Vec<_>>()))
        .unwrap_or_default()
}

/// As [`dkim_passed`], but only from the account's own server's block, never a named server's, read
/// as before, whether or not each value was kept whole: for one-click unsubscribe ([`own_verdict_headers`]).
pub(crate) fn dkim_passed_by_own_server(account: Option<&Account>, m: &Message) -> Vec<(String, Option<String>)> {
    own_verdict_headers(account, m).map(|headers| dkim_from(&headers)).unwrap_or_default()
}

/// What the account's own server says of a message's checks, short and safe to hand to an agent
/// (#1472): each method's result as a lower-case word (`pass`, `fail`, `softfail`, `none` …) and,
/// when a signature passed, whose domain signed it. A word the server writes that is not a plain
/// short one is left out, never passed on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub spf: Option<String>,
    pub dkim: Option<String>,
    pub dkim_domain: Option<String>,
    pub dmarc: Option<String>,
}

/// Longest result word and longest signer's domain a [`Summary`] carries.
const MAX_RESULT_WORD: usize = 16;
const MAX_SUMMARY_DOMAIN: usize = 100;

/// A result word as it goes into a [`Summary`]: letters and dashes, in lower case, at most
/// [`MAX_RESULT_WORD`] of them; `None` for anything else (a result is the first thing a clause
/// says, but a sender can put anything into a value).
fn result_word(word: &str) -> Option<String> {
    let ok = !word.is_empty() && word.len() <= MAX_RESULT_WORD && word.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
    ok.then(|| word.to_ascii_lowercase())
}

/// What the server of `account` says of `m`'s SPF, DKIM and DMARC checks: read from the
/// `Authentication-Results` it wrote ([`verdict_headers`]: the topmost, and only when it is the
/// server's, with the rest of the server's own block, [`own_block`]), never from a lower one, which
/// the sender could have written. `None` when there is no such header or it says nothing of the
/// three: nothing is guessed. Of a message with header lines left out ([`Message::headers_cut`])
/// only the failure that is warned about is told ([`failed_check`]).
pub fn summary<'a>(to: impl Into<Receiver<'a>>, m: &Message) -> Option<Summary> {
    let to = to.into();
    let account = to.account;
    if m.headers_cut {
        let fail = Some("fail".to_string());
        return failed_check(to, m).map(|failed| match failed {
            Failed::Dmarc | Failed::DmarcPolicyNone => Summary { dmarc: fail, ..Summary::default() },
            Failed::Spf => Summary { spf: fail, ..Summary::default() },
        });
    }
    // Whether the verdicts are a server the owner named: its run is unplaced, so its DMARC word is
    // read as [`vouched`] reads it (a suppressed pass is not told), never turned into a hard failure
    // the way the account's own placed block is ([`failed_check`], #2198).
    let named = own_block(account, m, false).is_some_and(|(_, named)| named);
    // iCloud gives each verdict in a header of its own (#2706).
    // (Of a value that wasn't read whole no pass is told: the rest may take it back.)
    let told = |value: &&str| {
        let (mut parsed, whole) = clauses(value);
        parsed.retain(|words| whole || result(words).is_none_or(|(_, word)| word != "pass"));
        parsed
    };
    let parsed: Vec<Vec<String>> = verdict_headers(account, m)?.iter().flat_map(told).collect();
    let first_of =
        |wanted: &str| parsed.iter().filter_map(|words| result(words)).find(|(method, _)| method == wanted).and_then(|(_, word)| result_word(&word));
    // Whether a signature passed does not depend on how long its domain is: only the domain shown
    // is left out when it is over the cap. A pass read from a value not kept whole is left out
    // ([`dkim_passed`]), as `told` drops it above: its unread tail may take it back.
    let signed = dkim_passed(account, m).into_iter().next().map(|(d, _)| d);
    let found = Summary {
        spf: first_of("spf"),
        // A signature that passed is the news, whatever order the server listed them in.
        dkim: if signed.is_some() { Some("pass".into()) } else { first_of("dkim") },
        dkim_domain: signed.filter(|d| d.len() <= MAX_SUMMARY_DOMAIN),
        // A named server's bare `dmarc=pass` is not shown where it doesn't count ([`vouched`]); its
        // unplaced run is read for the word it wrote, never made a hard failure. The account's own
        // placed block is told as [`failed_check`] tells it: of two it don't agree on, the failure.
        dmarc: if named {
            first_of("dmarc").filter(|word| word != "pass" || !dmarc_failed(account, m))
        } else {
            match failed_check(to, m) {
                Some(Failed::Dmarc | Failed::DmarcPolicyNone) => Some("fail".into()),
                _ => first_of("dmarc"),
            }
        },
    };
    (found.spf.is_some() || found.dkim.is_some() || found.dmarc.is_some()).then_some(found)
}

/// Whether the `Authentication-Results` value `value` gives a DMARC verdict: a `dmarc` (or
/// `compauth`) clause of any result, or a part not read ([`clauses`]) where one may stand.
///
/// A named server's `compauth` counts here too, on purpose: this only gates whether a `dkim=pass`
/// may stand in as the verdict ([`vouched`]), and a named filter that reported a composite verdict
/// has given its word on the sender, so its own `dkim=pass` should not override that word. A named
/// `compauth` is still never believed as a pass itself (that gate is `!named`), so the worst this
/// does is leave a sender unconfirmed, never confirm one the filter did not (#2198 review).
fn dmarc_verdict(value: &str) -> bool {
    let (parsed, whole) = clauses(value);
    !whole
        || parsed.iter().any(|words| {
            words.first().is_some_and(|result| {
                let method = result.split(['/', '=']).next().unwrap_or_default();
                method.eq_ignore_ascii_case("dmarc") || method.eq_ignore_ascii_case("compauth")
            })
        })
}

/// Which check the server says the sender failed, the gravest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Failed {
    Dmarc,
    /// SPF for the sender's domain, when the server gave no DMARC verdict.
    Spf,
    /// DMARC, for a domain whose policy (`p=none`) asks for nothing to be done about mail that
    /// fails: a caution, not a warning.
    DmarcPolicyNone,
}

impl Failed {
    /// The method's name as RFC 8601 writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Failed::Dmarc | Failed::DmarcPolicyNone => "dmarc",
            Failed::Spf => "spf",
        }
    }
}

/// Whether the account's own server says the sender of `m` failed its checks: an
/// `Authentication-Results` it wrote ([`own_block`]) has `dmarc=fail` for the sender's domain (a clause
/// that names no `header.from` judged the `From:` it had, which is the sender's), or, when none has
/// a `dmarc` clause at all, `spf=fail` for a `smtp.mailfrom` at the sender's domain or one under
/// the domain it judged; a DMARC failure for a domain whose policy is `p=none` is
/// [`Failed::DmarcPolicyNone`]. A server that says nothing, or says it of another domain, gives `None`,
/// and so does Exchange Online's `compauth=pass` for the sender, which is its last word, and its
/// `compauth=none reason=905`, which says it didn't enforce DMARC because the mail came through
/// another service first ([`complex_routing`]), for a sender outside the owner's organisation
/// ([`own_organisation`]).
///
/// The server's headers are read as one. Where they are told from a sender's by the hop below
/// them and header lines were left out ([`Message::headers_cut`]), that hop may be missing and a
/// lower one a sender's: each is then read by itself, so that no word in one takes back a failure
/// in another.
pub fn failed_check<'a>(to: impl Into<Receiver<'a>>, m: &Message) -> Option<Failed> {
    let to = to.into();
    let account = to.account;
    let (block, named) = own_block(account, m, true)?;
    // A named server's run is unplaced, hostile input ([`named_run`] reads it without placement for
    // a failure): a value too long to read whole may hide the filter's genuine `dmarc=fail` in the
    // part [`clauses`] dropped, so fail closed and keep the warning rather than read a truncated run
    // as a pass. The account's own placed block is the provider's well-formed header, which the
    // vouching path already guards on the same flag.
    if named && block.iter().any(|value| !clauses(value).1) {
        return Some(Failed::Dmarc);
    }
    // (Several under one id: a provider's block has an id of its own for each.)
    let by_the_hop = matches!(block.as_slice(), [first, second, ..] if authserv_id(first) == authserv_id(second));
    if m.headers_cut && by_the_hop {
        // (The topmost is the server's: with a DMARC verdict there, an SPF failure below is no failure, as
        // when they are read as one. Of the failures left, the gravest is told.)
        let judged = block.first().is_some_and(|top| clauses(top).0.iter().filter_map(|words| result(words)).any(|(method, _)| method == "dmarc"));
        let failures = block.iter().filter_map(|value| failed_in(to, m, &clauses(value).0, named));
        // A placed DMARC verdict on top lets a lower SPF failure go, but only for the account's own
        // block: on a named run (unplaced, hostile) an SPF failure must stand, as the ordinary path
        // keeps it with `dmarc_said && !named`, or padding a named message would drop its warning.
        return failures.filter(|failed| named || !judged || *failed != Failed::Spf).min();
    }
    failed_in(to, m, &block.iter().flat_map(|value| clauses(value).0).collect::<Vec<_>>(), named)
}

/// What [`failed_check`] makes of these clauses; `named` marks a server the owner named, whose run
/// is unplaced so a positive verdict in it may only add a warning, never clear one.
fn failed_in(to: Receiver<'_>, m: &Message, clauses: &[Vec<String>], named: bool) -> Option<Failed> {
    // Unlike `vouched`, any address is read: a sender whose name is written in other letters
    // (`itd\u{435}sk@lumen.example`) must not slip by for it. Domains compare as letters, with
    // `xn--` labels read back into them, so `header.from` may be written either way.
    let sender_domain = sender_warnings::sender_domain(&m.from.email)?;
    let judged =
        |words: &[String], key: &str| property(words, key).map(|v| sender_warnings::sender_domain(v).or_else(|| sender_warnings::normal_domain(v)));
    let of_sender = |words: &[String]| judged(words, "header.from").is_none_or(|j| j.is_some_and(|j| judged_for(&j, &sender_domain)));
    // A positive verdict may clear a failure only when the clauses are the account's own placed,
    // validated block (`named` false: [`provider_block`] or [`exchange_online_results`]). A named
    // server's failure clauses are an unplaced run ([`named_run`]) that holds whatever a sender
    // wrote under its id, so on it a forged positive may only add a warning, never take one away:
    // the two overrides below (Exchange Online's composite `compauth`, and a passing or absent
    // DMARC standing in for the SPF fallback) are read only when `named` is false.
    //
    // Exchange Online's composite verdict overrides a DMARC failure it chose to let through, and
    // so does its word that it didn't enforce DMARC because of the route, but not for a domain of
    // the owner's organisation: Exchange says that of everything a tenant behind a gateway gets, a spoof of a
    // colleague sent straight to Microsoft 365 past the gateway among it.
    let routed = |words: &[String]| complex_routing(words) && !own_organisation(to, &sender_domain);
    if !named
        && clauses.iter().any(|words| {
            result(words).is_some_and(|(method, outcome)| method == "compauth" && (outcome == "pass" || (outcome == "none" && routed(words))))
                && of_sender(words)
        })
    {
        return None;
    }
    let mut dmarc_said = false;
    for words in clauses {
        let Some((method, outcome)) = result(words) else { continue };
        if method != "dmarc" {
            continue;
        }
        dmarc_said = true;
        if outcome == "fail" && of_sender(words) {
            return Some(if policy_none(words) { Failed::DmarcPolicyNone } else { Failed::Dmarc });
        }
    }
    // A placed DMARC pass (or a DMARC verdict that wasn't a failure) means a failing SPF needn't be
    // warned of; on an unplaced named run it must not, or a sender's forged `dmarc=pass` below the
    // filter's genuine `spf=fail` would clear the warning.
    if dmarc_said && !named {
        return None;
    }
    let spf_fails = clauses.iter().any(|words| {
        result(words).is_some_and(|(method, outcome)| method == "spf" && outcome == "fail")
            && judged(words, "smtp.mailfrom").flatten().is_some_and(|j| j == sender_domain || judged_for(&sender_domain, &j))
    });
    spf_fails.then_some(Failed::Spf)
}

/// Whether a `compauth` clause gives Exchange Online's reason `905`: it didn't enforce DMARC
/// because of complex routing, which is what it says when the mail came through another service
/// first (a filtering gateway in front of Microsoft 365, or an organisation's own server). Such a
/// service sends from an address the sender's SPF doesn't name, and may change the message under
/// the sender's signature (a rewritten link, a banner, a tag on the subject), so `dmarc` and
/// `spf` fail for senders who are who they say. Exchange gives the code from how the tenant's
/// mail is routed, not from the message: it says it too of mail sent straight to Microsoft 365
/// past the gateway, which is why it doesn't count for the owner's own domains
/// ([`own_organisation`]). Only that one code: the other codes of `compauth=none` (an
/// administrator's allow list, among others) let mail by for reasons that say nothing of the
/// checks, which then still stand.
fn complex_routing(words: &[String]) -> bool {
    property(words, "reason") == Some("905")
}

/// Whether `sender_domain` (as [`sender_warnings::sender_domain`] reads it) is of the
/// organisation of `account`'s own address: its registrable part ([`sender_warnings::registrable`])
/// is that of the account's domain, so `hr.lumen.example` and `lumen.example` are one, and
/// `lumen.example.org` is not. The account's address is read as the sender's is: lower case,
/// `xn--` labels as the letters they stand for, no dot at the end. No account, or no domain in
/// its address, has no own domain. Of the mailbox the account is in, every domain that is the
/// organisation's ([`crate::organisation`]) is as good: mail from one is not tagged External, so
/// a failure not told of would leave a forgery with no mark at all (#3005 review).
fn own_organisation(to: Receiver<'_>, sender_domain: &str) -> bool {
    to.account
        .and_then(|account| sender_warnings::sender_domain(&account.email))
        .is_some_and(|own| sender_warnings::registrable(&own) == sender_warnings::registrable(sender_domain))
        || to.mailbox.is_some_and(|mailbox| mailbox.is_of_organisation(sender_domain))
}

/// Whether a `dmarc` clause says the domain's policy is `none`: in the server's comment
/// (`(p=NONE sp=NONE dis=NONE)`) or the registered property for it (`policy.dmarc`, or DMARCbis's
/// `policy.published-domain-policy`). Another policy, or none said, is not. Exchange Online's
/// `action=none` says what it did with the message, not the domain's policy, and is not read:
/// that keeps the warning red, which is the safe way to be wrong.
fn policy_none(words: &[String]) -> bool {
    words.iter().skip(1).any(|word| {
        let word = word.to_ascii_lowercase();
        word == "(p=none"
            || word
                .split_once('=')
                .is_some_and(|(key, value)| matches!(key, "policy.dmarc" | "policy.published-domain-policy") && value.trim_matches('"') == "none")
    })
}

/// Whether a verdict on the domain `judged` stands for mail from `sender_domain`: the same name,
/// or a name under it, as Gmail names the organisation's domain (`shop.example` for mail from
/// `news.shop.example`) and as an organisation signs for its names; never a bare suffix such as
/// `co.uk`, which is nobody's organisation.
fn judged_for(judged: &str, sender_domain: &str) -> bool {
    judged == sender_domain
        || (judged.contains('.') && !provider::is_public_suffix(judged) && sender_domain.strip_suffix(judged).is_some_and(|head| head.ends_with('.')))
}
