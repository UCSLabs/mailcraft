// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The signatures a JMAP server keeps for its identities (RFC 8621 §6), taken in (#3185).
//!
//! By the rules an Exchange server's is taken in by ([`super::ews_signature`]): read, never written
//! back; taken in again only when the server's words change; never over a signature of the
//! owner's; cleaned as any HTML signature is. Each address has its own, named `<address> (JMAP)`,
//! and an alias whose signature is the account's own one gets no copy of it.
//!
//! The first time, the account starts its mail with the signature of its own address, when it has
//! none chosen. An alias starts with its own for as long as the account does too
//! ([`Account::server_signature`]).

use mailcraft_model::sync::{EwsSignature, IdentitySignature, MAX_SIGNATURE_HTML, MAX_SIGNATURE_TEXT};
use mailcraft_model::{Account, Id, MAX_SENDER_ADDRESSES, Mailbox, ServerSignature};

use super::ews_signature::{MAX_SIGNATURES, seen, write_in};

/// Most signatures looked at of a result: a run reads a thousand identities at the most.
const MAX_LISTED: usize = 1_000;

/// The signatures of a result held to sizes before anything looks at them. (By bytes, so that none
/// is walked or copied to know it; [`EwsSignature::within_bounds`] is the exact rule, after.)
pub(crate) fn bounded(listed: &mut Vec<IdentitySignature>) {
    listed.truncate(MAX_LISTED);
    listed.retain(|x| x.html.len() <= MAX_SIGNATURE_HTML && x.text.len() <= MAX_SIGNATURE_TEXT.saturating_mul(4));
}

/// Take in the signatures `listed` for `account`: the names of those it wrote.
pub(crate) fn take(mb: &mut Mailbox, account: Id, listed: &[IdentitySignature]) -> Vec<String> {
    let mut names = Vec::new();
    let Some(a) = mb.account_mut(account).ok().filter(|a| a.sender_addresses_from_server()) else { return names };
    a.server_signatures.read = true;
    let main = a.email.trim().to_string();
    let is_main = |x: &IdentitySignature| x.email.trim().eq_ignore_ascii_case(&main);
    let of_main = listed.iter().find(|x| is_main(x)).map(|x| seen(&words(x)));
    // (The account's own first: an alias's default looks at the account's.)
    let own = listed.iter().filter(|x| is_main(x)).take(1);
    // (Only those the account has count towards the most.)
    let aliases = listed.iter().filter(|x| !is_main(x) && a.sender_address(x.email.trim()).is_some());
    let taken: Vec<_> = own.chain(aliases.take(MAX_SENDER_ADDRESSES)).collect();
    for x in taken {
        let found = words(x);
        let email = x.email.trim();
        // (One it had of its own follows the server, whatever that says now.)
        let copy = !is_main(x) && of_main == Some(seen(&found)) && mb.account(account).is_some_and(|a| taken_for(a, email).is_none());
        if found.is_empty() || !found.within_bounds() || copy {
            continue;
        }
        names.extend(take_one(mb, account, email, &found));
    }
    names
}

fn words(x: &IdentitySignature) -> EwsSignature {
    EwsSignature { html: x.html.clone(), text: x.text.clone(), on_new: true, on_reply: true }
}

fn taken_for<'a>(a: &'a Account, email: &str) -> Option<&'a ServerSignature> {
    a.server_signatures.taken.iter().find(|x| x.email.eq_ignore_ascii_case(email))
}

fn take_one(mb: &mut Mailbox, account: Id, email: &str, found: &EwsSignature) -> Option<String> {
    let a = mb.account(account)?;
    let main = a.email.trim().eq_ignore_ascii_case(email);
    let before = taken_for(a, email).cloned();
    let fingerprint = seen(found);
    if before.as_ref().is_some_and(|x| x.seen == fingerprint) {
        return None;
    }
    let last = before.as_ref().map_or("", |x| x.name.as_str());
    let Some(name) = write_in(mb, email, "JMAP", last, found) else {
        // One that found no room is asked for again.
        if mb.signatures.len() >= MAX_SIGNATURES && mb.signature(last).is_none() {
            mb.account_mut(account).ok()?.server_signatures.read = false;
        }
        return None;
    };
    let a = mb.account_mut(account).ok()?;
    if before.is_none() {
        if main && a.signature.is_empty() && a.reply_signature.is_none() {
            a.signature.clone_from(&name);
        }
        // Full of addresses the server had once: those make room.
        if a.server_signatures.taken.len() > MAX_SENDER_ADDRESSES {
            let mut taken = std::mem::take(&mut a.server_signatures.taken);
            taken.retain(|x| x.email.eq_ignore_ascii_case(a.email.trim()) || a.sender_address(&x.email).is_some());
            a.server_signatures.taken = taken;
        }
    }
    let now = ServerSignature { email: email.to_string(), seen: fingerprint, name: name.clone() };
    match a.server_signatures.taken.iter_mut().find(|x| x.email.eq_ignore_ascii_case(email)) {
        Some(x) => *x = now,
        None => a.server_signatures.taken.push(now),
    }
    Some(name)
}

#[cfg(test)]
#[path = "jmap_signatures_tests.rs"]
mod tests;
