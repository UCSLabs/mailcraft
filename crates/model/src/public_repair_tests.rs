// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The repair of public mirrors whose account the file numbered wrong (#1270 review).

use crate::*;

/// An account id beyond the biggest one a mailbox uses: repair gives the account a fresh one.
const OUT_OF_RANGE: Id = (1 << 53) + 7;

/// A saved Exchange account with an out-of-range id is given a fresh number — and its public
/// mirrors go with it: a stale public calendar the owner no longer has picked is removed together
/// with its events, instead of surviving for ever because the repair looked for it under the
/// number it had just abandoned (#1270 review).
#[test]
fn a_stale_public_calendar_goes_when_its_account_is_renumbered() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb.add_event(Event { calendar: 40, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.calendar(40).is_none(), "the mirror goes even though its account was renumbered by the repair itself");
    assert!(mb.event(event).is_none(), "and its cached events with it");
}
