// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is asked of, and done to, the rows of the calendars with nothing but the mailbox at hand:
//! whose a row is, whether it may be written to, and where what the owner wrote goes when a
//! calendar has to go. Below the calendar commands, which pass these on under their own names, as
//! undo, the session and the import need them too (malard on #3184).

use std::collections::HashSet;

use mailcraft_model::remote::{EventChange, EventChangeKind, at_address};
use mailcraft_model::{Account, AccountKind, Calendar, Event, Id, Mailbox, Origin, Rgb, Rights};

use crate::{CmdError, Session};

/// Our own palette for calendars, cycled.
const COLORS: [Rgb; 6] =
    [Rgb(0x2E, 0x8B, 0x57), Rgb(0xE0, 0x7B, 0x1F), Rgb(0x7E, 0x57, 0xC2), Rgb(0xD1, 0x3B, 0x3B), Rgb(0x1A, 0x9B, 0xA6), Rgb(0xD9, 0xA4, 0x0C)];

/// The colour the mailbox's next calendar gets.
pub(crate) fn next_color(mailbox: &mailcraft_model::Mailbox) -> Rgb {
    COLORS.get(mailbox.calendars.len() % COLORS.len()).copied().unwrap_or_default()
}

pub const LOCAL_CALENDAR: &str = "On this computer";

/// Most calendars a mailbox has, as for the ones made here.
pub(crate) const MAX_CALENDARS: usize = 200;

/// The account whose server keeps an item of this origin, for as long as the mailbox has that
/// account. Such an item is a copy of the server's. (When the account is gone nothing will ever
/// update the item again: it is then the mailbox's own, to change or delete like any other.)
pub fn keeper<'a>(mailbox: &'a Mailbox, origin: &Origin) -> Option<&'a Account> {
    if origin.is_local() { None } else { mailbox.account(origin.account) }
}

/// Whether this row of the calendars is a public folder's ([`is_mirror`]).
pub(crate) fn is_mirror_row(mb: &Mailbox, c: &mailcraft_model::Calendar) -> bool {
    c.group == mailcraft_model::PUBLIC_GROUP && c.origin.account != 0 && mb.account(c.origin.account).is_none_or(|a| a.kind == AccountKind::Exchange)
}

/// Whether the calendar `id` is a public folder's, whatever its rights say at the moment: it is
/// only read. The window asks before opening a dialog that would promise a write to it (#1270
/// review); the engine guards the command itself.
pub fn is_mirror(mb: &Mailbox, id: Id) -> bool {
    mb.calendars.iter().any(|c| c.id == id && is_mirror_row(mb, c))
}

/// Whether the appointment sits on a public folder's mirror. The number alone says only that a
/// mirror stands under it: a repair can leave an ordinary calendar under the same number, and an
/// appointment whose account names exactly one ordinary row belongs to that row, not to the
/// mirror (#1270 review round 40). So does one made on this computer, which no server ever named,
/// beside the mailbox's own row, or several of them (CodeRabbit on #3243 and #3184). An appointment with a server's name but no
/// account, or whose account names no single ordinary row, can't be told from the mirror's and
/// waits out the refusal.
pub fn holds_on_mirror(mb: &Mailbox, e: &mailcraft_model::Event) -> bool {
    if !is_mirror(mb, e.calendar) {
        return false;
    }
    if e.origin.account == 0 && !(e.origin.id.is_empty() && e.origin.series.is_empty()) {
        return true;
    }
    let ordinary = mb.calendars.iter().filter(|c| c.id == e.calendar && c.origin.account == e.origin.account).filter(|c| !is_mirror_row(mb, c));
    match ordinary.take(2).count() {
        0 => true,
        1 => false,
        // (Which of them it is in can't be said. One made here is in none but the mailbox's own.)
        _ => e.origin.account != 0,
    }
}

/// Whether an appointment may be a public folder's though no account of the mailbox keeps it: a server
/// named it, and a public folder's calendar stands under its number. One made on this computer is the
/// owner's, wherever a damaged file left it.
pub(crate) fn may_be_a_mirrors(s: &Session, e: &Event) -> bool {
    let named = !(e.origin.id.is_empty() && e.origin.series.is_empty());
    named && keeper(&s.mailbox, &e.origin).is_none() && holds_on_mirror(&s.mailbox, e)
}

/// Whether a calendar comes from its account's calendar server (#209), not from the server the
/// account's mail and other calendars are on: an account can have both (a Microsoft sign-in, an
/// Exchange server, JMAP), and what that server lists, is asked for or answers is not about this one.
/// Its address says so ([`at_address`]), whatever the account's settings have of it: after an undo
/// they may not have it, and it is still no other server's.
pub fn from_dav(mailbox: &Mailbox, calendar: &Calendar) -> bool {
    keeper(mailbox, &calendar.origin).is_some() && at_address(&calendar.origin.id)
}

/// `dav_addable`, asked of something in `calendar` that belongs to `account`: when a damaged
/// file left two rows under one number, the row of that account decides, as in [`writable_of`] —
/// a public folder's mirror under the number of a calendar server's calendar takes nothing of
/// that server's (#1270 review).
pub fn dav_addable_of(mailbox: &Mailbox, calendar: Id, account: Id) -> bool {
    let Some(c) = row_of(mailbox, calendar, account) else { return false };
    let Some(server) = mailbox.account(c.origin.account).and_then(|a| a.dav.as_ref()) else { return false };
    !c.origin.id.is_empty()
        && server.collections.iter().any(|k| {
            k.href == c.origin.id
                && !k.contacts
                && !k.read_only
                && (k.components.is_empty() || k.components.iter().any(|x| x.eq_ignore_ascii_case("VEVENT")))
        })
}

/// Whether the calendar `c` is a Microsoft 365 group's, opened by its address (#2353): the account
/// keeps the group's id with the address.
pub(crate) fn is_group_calendar(mailbox: &Mailbox, c: &mailcraft_model::Calendar) -> bool {
    let Some(address) = mailcraft_model::remote::opened_address(&c.origin.id) else { return false };
    keeper(mailbox, &c.origin).is_some_and(|a| a.opened_calendars.iter().any(|o| !o.group.is_empty() && o.address.eq_ignore_ascii_case(&address)))
}

/// The row of `calendar` that something of `account` in it belongs to: a damaged file can leave
/// two rows under one number, and then the account tells them apart. With no row of that account
/// (and for a number asked for on its own, account 0, no row of the mailbox's own) it is the first.
/// Where that account has a public folder's there as well, their order says nothing: its one
/// ordinary row is meant, and the public folder's, which is only read, where it has several
/// ([`holds_on_mirror`], CodeRabbit on #3184).
pub(crate) fn row_of(mailbox: &Mailbox, calendar: Id, account: Id) -> Option<&mailcraft_model::Calendar> {
    let rows = || mailbox.calendars.iter().filter(|c| c.id == calendar && c.origin.account == account);
    let mirror = rows().find(|c| is_mirror_row(mailbox, c));
    let mut ordinary = rows().filter(|c| !is_mirror_row(mailbox, c));
    match (ordinary.next(), mirror) {
        (Some(_), Some(mirror)) if ordinary.next().is_some() => Some(mirror),
        (ordinary, mirror) => ordinary.or(mirror).or_else(|| mailbox.calendar(calendar)),
    }
}

/// The same, asked of a change to something in `calendar` that belongs to `account`: when an
/// ambiguous split left an ordinary calendar and a public mirror under one number, the row of
/// the appointment's own account decides — an appointment of the ordinary account is not judged
/// by the mirror's read-only rights (#1270 review round 40). An account that names no row, and
/// a unique number, keep the single-row answer.
pub(crate) fn writable_of(mailbox: &Mailbox, calendar: Id, account: Id) -> Result<(), CmdError> {
    match row_of(mailbox, calendar, account) {
        // A copy of a calendar on the web (Internet Calendars): the next look would take a change back.
        Some(c) if c.is_subscribed() => Err(failed!("The calendar \"{name}\" is a copy of one on the web: it can only be read here.", name = c.name)),
        Some(c) if is_mirror_row(mailbox, c) => {
            Err(failed!("The calendar \"{name}\" is a public folder, which is only read: it can't be changed from here.", name = c.name))
        }
        // A shared mailbox's calendar, with the rights this account has on it (#70): the owner
        // of the mailbox sets them, and they are read again at every listing.
        Some(c) if !c.can_edit() && keeper(mailbox, &c.origin).is_some_and(Account::is_shared) => {
            if c.rights == Rights::FreeBusy {
                Err(failed!(
                    "The shared mailbox's calendar \"{name}\" only shows when its owner is busy: this account can't change it.",
                    name = c.name
                ))
            } else {
                Err(failed!(
                    "This account may only read the shared mailbox's calendar \"{name}\": the mailbox's owner hasn't given it edit rights (or they haven't been read yet).",
                    name = c.name
                ))
            }
        }
        // A calendar on a calendar server (#209): one the server lets new events into takes
        // what `writable_for_new` and `dav_changeable` allow (D6), and nothing else yet; one
        // it doesn't is read only. (Whatever rights a file says it has: the server says them.)
        Some(c) if from_dav(mailbox, c) => {
            if dav_addable_of(mailbox, calendar, c.origin.account) {
                Err(failed!("The calendar \"{name}\" is on a calendar server: this version can't send that change to it yet.", name = c.name))
            } else {
                Err(failed!(
                    "The calendar \"{name}\" on the calendar server can only be read: the server doesn't let this account change it.",
                    name = c.name
                ))
            }
        }
        // A JMAP account's calendar (#1072): read down, and this version sends nothing up.
        Some(c) if !c.can_edit() && keeper(mailbox, &c.origin).is_some_and(|a| a.kind == mailcraft_model::AccountKind::Jmap) => {
            Err(failed!("The calendar \"{name}\" is on a JMAP server: this version reads it but can't send changes to it yet.", name = c.name))
        }
        // A Microsoft 365 group's (#2353): Graph never says it can be changed; the job does,
        // for a member whose sign-in may change groups. Which of those it lacked isn't kept, so
        // each is named.
        Some(c) if !c.can_edit() && is_group_calendar(mailbox, c) => Err(failed!(
            "The Microsoft 365 group's calendar \"{name}\" can only be read for now, for one of these reasons: your organisation's administrator hasn't allowed MailCraft to change groups (Group.ReadWrite.All) or your organisation asks for a further step of signing in first, this account isn't a member of the group, or whether it is couldn't be checked just now. It is checked again with the next look at the calendars.",
            name = c.name
        )),
        Some(c) if !c.can_edit() && keeper(mailbox, &c.origin).is_some() => {
            if c.rights == Rights::FreeBusy {
                Err(failed!("The calendar \"{name}\" only shows when its owner is busy: this account can't change it.", name = c.name))
            } else {
                Err(failed!("The calendar \"{name}\" can only be read: its owner hasn't let this account change it.", name = c.name))
            }
        }
        _ => Ok(()),
    }
}

/// The events of `calendar` made or changed here and not sent yet: nothing else has them so. Those
/// no server has named are among them also when no change of theirs waits, as a creation a server
/// refused leaves one where there was no calendar to keep it in (CodeRabbit on #3243).
fn unsent_in(mailbox: &Mailbox, calendar: Id) -> impl Iterator<Item = Id> + '_ {
    let waits = |change: &&EventChange| matches!(change.kind, EventChangeKind::Create | EventChangeKind::Update);
    let there = move |id: &Id| mailbox.event(*id).is_some_and(|event| event.calendar == calendar);
    let unnamed = mailbox.events.values().filter(move |e| e.calendar == calendar && e.origin.id.is_empty() && e.origin.series.is_empty());
    mailbox.event_changes.iter().filter(waits).map(|change| change.event).filter(there).chain(unnamed.map(|e| e.id))
}

/// Whether `calendar` can go without taking what wasn't sent yet with it: there is none, or a
/// calendar of the mailbox's own is here to take it ([`give_up_calendar`]), so that none is made and
/// the place is really free.
pub(crate) fn can_give_up(mailbox: &Mailbox, calendar: Id) -> bool {
    own_alone(mailbox).is_some() || unsent_in(mailbox, calendar).next().is_none()
}

/// Remove `calendar`, one the server no longer lists, for the place it takes. What was made or
/// changed on it here and not sent yet is kept in a calendar of the mailbox's own first, as when a
/// download removes it (`keep_unsent`, CodeRabbit on #3243). Only one that [`can_give_up`].
pub(crate) fn give_up_calendar(mailbox: &mut Mailbox, calendar: Id) {
    let unsent: HashSet<Id> = unsent_in(mailbox, calendar).collect();
    for id in &unsent {
        if keep_on_this_computer(mailbox, *id) {
            log::warn!("calendar: an event not yet sent was in a calendar the server no longer lists; kept on this computer");
        }
    }
    // (A deletion stays, as in [`forget_calendars`]: of the original of one that was moved here.)
    mailbox.event_changes.retain(|change| change.kind == EventChangeKind::Delete || !unsent.contains(&change.event));
    forget_calendars(mailbox, &[calendar]);
}

/// Remove the calendars `ids` and their events from the mailbox, and the changes of those events
/// that still waited, but for deletions: what those took away went before. (Only those: what else is given up is for a path that tells the owner, as
/// `settle_changes`.) How many events went. (Calendars opened by address that the
/// owner removes, #70.)
pub(crate) fn forget_calendars(mailbox: &mut Mailbox, ids: &[Id]) -> usize {
    let events: Vec<Id> = mailbox.events.values().filter(|event| ids.contains(&event.calendar)).map(|event| event.id).collect();
    for id in &events {
        let _ = mailbox.remove_event(*id);
    }
    mailbox.calendars.retain(|calendar| !ids.contains(&calendar.id));
    let gone: HashSet<Id> = events.iter().copied().collect();
    // (A deletion stays: it is of an event that went before, also when it goes by the id of the copy
    // that was moved here, whose original is still to be taken off.)
    mailbox.event_changes.retain(|change| change.kind == EventChangeKind::Delete || !gone.contains(&change.event));
    events.len()
}

/// The first calendar that is this computer's alone: no server keeps it, it is no copy of one on
/// the web, and none that is has its number too, as a damaged file can leave it. In such a one an
/// event would be held for the server's, or go when the copy is next read (#3184 review).
pub(crate) fn own_alone(mailbox: &Mailbox) -> Option<Id> {
    own_alone_without(mailbox, |_| false)
}

/// Whether `id` names only rows of the mailbox's own, with no server, web or mirror row beside them.
pub(crate) fn own_alone_id(mailbox: &Mailbox, id: Id) -> bool {
    id != 0 && own_alone_without(mailbox, |calendar| calendar.id != id) == Some(id)
}

/// [`own_alone`] once the rows `going` have gone.
pub(crate) fn own_alone_without(mailbox: &Mailbox, going: impl Fn(&Calendar) -> bool) -> Option<Id> {
    let own = |c: &Calendar| keeper(mailbox, &c.origin).is_none() && !c.is_subscribed() && !is_mirror_row(mailbox, c);
    let rows = || mailbox.calendars.iter().filter(|c| !going(c));
    let mut seen = HashSet::new();
    let mut duplicated = HashSet::new();
    for calendar in rows() {
        if !seen.insert(calendar.id) {
            duplicated.insert(calendar.id);
        }
    }
    let others: HashSet<Id> = rows().filter(|c| !own(c)).map(|c| c.id).collect();
    rows().find(|c| own(c) && !others.contains(&c.id) && !duplicated.contains(&c.id)).map(|c| c.id)
}

/// [`own_home`], and one made anyway where the table has no room for it: for what the owner
/// wrote, which needs a calendar whatever [`MAX_CALENDARS`] says.
pub(crate) fn own_calendar_or_new(mailbox: &mut Mailbox) -> Id {
    own_home(mailbox).unwrap_or_else(|| new_own_calendar(mailbox))
}

/// A new calendar of the mailbox's own: the last, or where there are more than there may be the last
/// that is listed, as what the owner wrote is in it (CodeRabbit on #3184).
fn new_own_calendar(mailbox: &mut Mailbox) -> Id {
    let (calendar, color) = (mailbox.alloc_id(), next_color(mailbox));
    let at = mailbox.calendars.len().min(MAX_CALENDARS - 1);
    mailbox.calendars.insert(at, Calendar { id: calendar, name: LOCAL_CALENDAR.into(), color, visible: true, ..Default::default() });
    calendar
}

/// Take an event that can't be on a server out of the server's calendar and keep it in one of
/// the mailbox's own (made when there is none): what the owner wrote is never thrown away.
/// Whether it is kept so. One whose number another calendar has too ([`own_alone`]) is taken only
/// when no other can be made.
pub(crate) fn keep_on_this_computer(mailbox: &mut Mailbox, id: Id) -> bool {
    if mailbox.event(id).is_none() {
        return false;
    }
    let Some(own) = own_home(mailbox) else { return false };
    put_in_own(mailbox, id, own)
}

/// [`keep_on_this_computer`] for what goes with its calendar otherwise, or at the next read of the
/// copy whose number that has: in a calendar that is the mailbox's alone, made where there is none
/// whatever [`MAX_CALENDARS`] says (CodeRabbit on #3184).
pub(crate) fn keep_whatever_the_room(mailbox: &mut Mailbox, id: Id) -> bool {
    if mailbox.event(id).is_none() {
        return false;
    }
    let own = own_alone(mailbox).unwrap_or_else(|| new_own_calendar(mailbox));
    put_in_own(mailbox, id, own)
}

fn put_in_own(mailbox: &mut Mailbox, id: Id, own: Id) -> bool {
    match mailbox.event_mut(id) {
        Ok(event) => {
            event.calendar = own;
            event.origin = Origin::default();
            true
        }
        Err(_) => false,
    }
}

/// The calendar [`keep_on_this_computer`] keeps an event in, made when there is none; `None` when
/// there is no room for one either.
pub(crate) fn own_home(mailbox: &mut Mailbox) -> Option<Id> {
    let any =
        mailbox.calendars.iter().find(|c| keeper(mailbox, &c.origin).is_none() && !c.is_subscribed() && !is_mirror_row(mailbox, c)).map(|c| c.id);
    match own_alone(mailbox) {
        Some(own) => Some(own),
        None if mailbox.calendars.len() < MAX_CALENDARS => Some(new_own_calendar(mailbox)),
        None => any,
    }
}
