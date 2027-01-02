// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts merged into one, where an account's server keeps them (`people.merge`,
//! `people.mergeExact`): what each server is told, and in which order.
//!
//! **Nothing goes before what it went into is there.** Here a merge is at once: the kept contact
//! has everything and the others are gone. Their servers hear of it as of any edit and any deletion
//! ([`note_contact`]), but where the kept contact has something to go up itself, the deletions wait
//! until its server has taken that ([`super::contacts_move::held_deletions`]). The contacts merged
//! into it are kept with it till then, as they were ([`MergeHold`]): in the mailbox file, so a
//! restart changes nothing, and with the contact, so that a Redo has the deletions wait again.
//!
//! **Refused.** When the server won't have the kept contact's change, the contacts merged into it
//! are back beside it ([`copies_back`]), with what the owner had changed of them, and that is said.
//!
//! **Nothing to wait for.** A kept contact whose server has all of it already (the copies were
//! exact), or that is kept on this computer, holds nothing: the deletions go at once.

use mailcraft_model::contact_sync::{ContactChangeKind, ContactField, MergeHold};
use mailcraft_model::{Contact, Id, Mailbox, Origin};

use super::contacts_remote::{home, note_contact, server_copy};
use super::fail;
use crate::CmdError;
use crate::undo::Touched;

/// Whether a change of `id` that waits carries what `hold` waits for.
fn carried(mailbox: &Mailbox, id: Id, hold: &MergeHold) -> bool {
    mailbox.contact_changes.iter().any(|n| n.contact == id && n.carries(hold))
}

/// Puts `contact` (the kept one as the merge leaves it) in place of what it was and takes `others`
/// away, and notes what their servers are to be told.
pub(super) fn join(mailbox: &mut Mailbox, mut contact: Contact, others: &[Id]) -> Result<(), CmdError> {
    let keep = contact.id;
    let server = server_copy(mailbox, keep);
    // (An edit of the owner's: what it adds to a list isn't taken for part of a change on its way.)
    let was = mailbox.contact_mut(keep)?;
    mailcraft_model::contact_sync::count_edits(was, &mut contact);
    *was = contact;
    note_contact(mailbox, keep, server)?;
    // What the kept contact has still to say to its server, whatever of it this merge changed: the
    // others may be the only ones there that say it.
    let waits = mailbox.contact_changes.iter().find(|n| n.contact == keep && n.kind != ContactChangeKind::Delete && n.wanted(mailbox));
    let fields = waits.map(|n| if n.kind == ContactChangeKind::Create { ContactField::ALL.into_iter().collect() } else { n.fields.clone() });
    let mut copies = Vec::new();
    for id in others {
        let server = server_copy(mailbox, *id);
        let mut copy = mailbox.contact(*id).cloned().ok_or_else(|| fail("the contact is gone"))?;
        mailbox.contacts_merged.insert(*id, (keep, std::sync::Arc::new(copy.clone())));
        // (Those that waited for this one wait for the kept one now.)
        copies.extend(copy.merge_hold.take().map(|hold| hold.copies).unwrap_or_default());
        copies.push(copy);
        mailbox.remove_contact(*id)?;
        note_contact(mailbox, *id, server)?;
    }
    if let Some(fields) = fields {
        let hold = mailbox.contact_mut(keep)?.merge_hold.get_or_insert_default();
        hold.fields.extend(fields);
        hold.copies.extend(copies);
    }
    Ok(())
}

/// The contacts merged into `kept` are back, as they were, and what waited to go to their servers is
/// worked out again. Whether there were any.
pub(super) fn copies_back(mailbox: &mut Mailbox, kept: Id) -> bool {
    if mailbox.contact(kept).is_none_or(|c| c.merge_hold.is_none()) {
        return false;
    }
    let hold = mailbox.contact_mut(kept).ok().and_then(|c| c.merge_hold.take()).unwrap_or_default();
    let mut any = false;
    for copy in hold.copies {
        if mailbox.contact(copy.id).is_none() {
            put_back(mailbox, copy);
            any = true;
        }
    }
    tidy(mailbox);
    any
}

/// A contact that is here waits for no other: one that is back, by a refusal or an undo, is what it
/// was, whichever contacts it had been merged into.
pub(super) fn tidy(mailbox: &mut Mailbox) {
    let stale = |mailbox: &Mailbox, c: &Contact| c.merge_hold.as_deref().is_some_and(|h| h.copies.iter().any(|c| mailbox.contact(c.id).is_some()));
    let stale: Vec<Id> = mailbox.contacts.values().filter(|c| stale(mailbox, c)).map(|c| c.id).collect();
    for id in stale {
        let Some(mut hold) = mailbox.contact_mut(id).ok().and_then(|c| c.merge_hold.take()) else { continue };
        hold.copies.retain(|c| mailbox.contact(c.id).is_none());
        if let Ok(c) = mailbox.contact_mut(id) {
            c.merge_hold = (!hold.copies.is_empty()).then_some(hold);
        }
    }
}

fn put_back(mailbox: &mut Mailbox, mut copy: Contact) {
    let noted = mailbox.contact_changes.iter().any(|n| n.contact == copy.id);
    let served = home(mailbox, copy.folder).is_some();
    if !served {
        // (Its account or its folder went meanwhile.)
        (copy.folder, copy.origin, copy.moved_from) = (0, Origin::default(), 0);
    }
    let server = match (noted, served) {
        (true, _) => server_copy(mailbox, copy.id),
        (false, true) if !copy.origin.id.is_empty() => Some(copy.clone()),
        _ => None,
    };
    let held = mailbox.from_file.contacts.contains(&copy.id);
    let id = mailbox.add_contact(Contact { merge_hold: None, ..copy });
    if held {
        // (Under another id than it had, perhaps: what came with a file waits for the owner all the same.)
        mailbox.from_file.contacts.insert(id);
    }
    if note_contact(mailbox, id, server).is_err()
        && let Ok(c) = mailbox.contact_mut(id)
    {
        // No room to have it made on its server: it is kept on this computer.
        (c.folder, c.origin, c.moved_from) = (0, Origin::default(), 0);
    }
}

/// Before the kept contacts of `account` go with it (or its server isn't followed any more): what
/// was merged into them and never got there is back, for the other accounts and this computer; what
/// is `account`'s own goes with the rest of it.
pub(super) fn account_goes(mailbox: &mut Mailbox, account: Id) {
    let kept: Vec<Id> = mailbox
        .contacts
        .values()
        .filter(|c| c.origin.account == account && !c.origin.id.is_empty() && c.merge_hold.is_some())
        .map(|c| c.id)
        .collect();
    for id in kept {
        copies_back(mailbox, id);
    }
}

/// Contacts merged into one that has nothing to go up any more, and which its server never took (a
/// file whose waiting changes were cut or couldn't be read): they are back.
pub(super) fn settle(mailbox: &mut Mailbox) {
    let stray: Vec<Id> =
        mailbox.contacts.values().filter(|c| c.merge_hold.as_deref().is_some_and(|hold| !carried(mailbox, c.id, hold))).map(|c| c.id).collect();
    for id in stray {
        copies_back(mailbox, id);
    }
}

/// `id`'s change was noted anew: what waited for it waits no more when it is through.
pub(super) fn release(mailbox: &mut Mailbox, id: Id) {
    let through = mailbox.contact(id).and_then(|c| c.merge_hold.as_deref()).is_some_and(|hold| !carried(mailbox, id, hold));
    if through && let Ok(c) = mailbox.contact_mut(id) {
        c.merge_hold = None;
    }
}

/// Done again, the merge in `mailbox` would take contact `id` away as it is `now`, and something of it
/// would be lost: the contact it went into is gone since, or a server or the owner changed the copy
/// after the merge was undone, which the kept contact has nothing of.
pub(super) fn stays(mailbox: &Mailbox, now: &Mailbox, id: Id) -> bool {
    let (None, Some(copy), Some((kept, was))) = (mailbox.contact(id), now.contact(id), mailbox.contacts_merged.get(&id)) else { return false };
    mailbox.contact(*kept).is_none() || copy.unlisted != was.unlisted || !ContactField::changed(was, copy).is_empty()
}

/// After an undo or a redo to `mailbox` from `now`: which contacts wait for `id`. Those the step
/// itself merged into it are as the step has it; every other as it is now (what its server took
/// since is through, whatever the step remembers).
pub(super) fn after_undo(mailbox: &mut Mailbox, now: &Mailbox, touched: &Touched, id: Id) {
    let step = mailbox.contact(id).and_then(|c| c.merge_hold.as_deref()).cloned();
    let current = now.contact(id);
    let held = current.and_then(|c| c.merge_hold.as_deref()).cloned();
    if step.is_none() && held.is_none() {
        return;
    }
    // (One that is here now, as the merge was undone, is there too.)
    let deleted_there =
        |c: &Contact| !c.origin.id.is_empty() && now.contact(c.id).is_none() && !now.contact_changes.iter().any(|n| n.contact == c.id);
    let mut hold = held.unwrap_or_default();
    if let Some(step) = step {
        hold.fields.extend(step.fields);
        for copy in step.copies {
            let waits = if current.is_some() { touched.changed_contact(copy.id) } else { !deleted_there(&copy) };
            if waits && !hold.copies.iter().any(|c| c.id == copy.id) {
                hold.copies.push(copy);
            }
        }
    }
    hold.copies.retain(|c| mailbox.contact(c.id).is_none());
    if let Ok(c) = mailbox.contact_mut(id) {
        c.merge_hold = (!hold.copies.is_empty()).then(|| Box::new(hold));
    }
}
