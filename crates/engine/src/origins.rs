// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which server keeps an item, and by what address.

use mailcraft_model::remote::at_address;
use mailcraft_model::{Account, Calendar, Mailbox, Origin};

/// The account whose server keeps an item of this origin, for as long as the mailbox has that
/// account. Such an item is a copy of the server's. (When the account is gone nothing will ever
/// update the item again: it is then the mailbox's own, to change or delete like any other.)
pub fn keeper<'a>(mailbox: &'a Mailbox, origin: &Origin) -> Option<&'a Account> {
    if origin.is_local() { None } else { mailbox.account(origin.account) }
}

/// Whether a calendar comes from its account's calendar server (#209), not from the server the
/// account's mail and other calendars are on: an account can have both (a Microsoft sign-in, an
/// Exchange server, JMAP), and what that server lists, is asked for or answers is not about this one.
/// Its address says so ([`at_address`]), whatever the account's settings have of it: after an undo
/// they may not have it, and it is still no other server's.
pub fn from_dav(mailbox: &Mailbox, calendar: &Calendar) -> bool {
    keeper(mailbox, &calendar.origin).is_some() && at_address(&calendar.origin.id)
}

/// Most calendars a mailbox has (as for those made elsewhere).
pub(crate) const MAX_CALENDARS: usize = 200;

/// The part of an item's key that is its resource's address.
pub(crate) fn resource_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}
