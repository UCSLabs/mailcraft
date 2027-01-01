// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Taking back a message held before anything of it was handed over (#1686). Open Draft and
//! Cancel Send work on a message held because it couldn't go as it was, so a wrong address can be
//! corrected and it goes once; a message that may already have gone, one a Bcc copy of went, and
//! a 5xx refusal stay held and can't be taken back.

use mailcraft_model::Message;
use mailcraft_model::sync::SyncResult;
use mailcraft_model::{FolderKind, Id};
use serde_json::json;

use crate::Session;
use crate::cmd::account::sync_request;

/// An IMAP account; the session and its id.
fn imap() -> (Session, Id) {
    let mut s = Session::empty();
    let a = s.run("account.add", &json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap()["id"].as_u64().unwrap();
    (s, a)
}

/// Queue a message with Send; its id in the Outbox.
fn queued(s: &mut Session, a: Id) -> Id {
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
    s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap()
}

/// What `sync_request` would send from `a`'s Outbox.
fn to_send(s: &Session, a: Id) -> Vec<Id> {
    sync_request(s, a).unwrap().outbox.iter().map(|m| m.id).collect()
}

fn apply(s: &mut Session, r: SyncResult) {
    s.run("sync.apply", &json!({"result": r})).unwrap();
}

/// benandez's first case: held for a wrong address, opened as a draft, and it goes once.
#[test]
fn a_hold_before_handover_opens_as_a_draft_and_goes_once() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(
        &mut s,
        SyncResult { account: a, refused_unsent: vec![(id, "\"maya@@lumen\" isn't an address mail can be sent to".into())], ..Default::default() },
    );
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && m.held_unsent, "held, with the fact that nothing went stored");
    assert!(to_send(&s, a).is_empty(), "a held message is not about to go");

    // Open Draft takes it back out of the Outbox.
    s.run("mail.editDraft", &json!({"id": id})).unwrap();
    let drafts = s.mailbox.folder_of_kind(a, FolderKind::Drafts).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.folder, drafts, "it is a draft now");
    assert!(m.draft && m.held.is_empty() && !m.held_unsent, "the hold and its fact are gone");

    // Written again (address corrected in the compose) and sent: it goes once, no second copy.
    let again = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(to_send(&s, a), vec![again], "it goes once");
    let outbox = s.mailbox.folder_of_kind(a, FolderKind::Outbox).unwrap();
    assert_eq!(s.mailbox.messages_in(outbox).map(|m| m.id).collect::<Vec<_>>(), vec![again], "one copy in the Outbox");
    assert_eq!(s.mailbox.messages_in(drafts).count(), 0, "the draft became the message, none left");
    assert!(again == id || s.mailbox.message(id).is_none(), "the held copy is not left behind");
}

/// benandez's second case: a message that may already have gone is refused by both commands.
#[test]
fn a_message_that_may_have_gone_cannot_be_taken_back() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    // Handed over, the answer lost: it may have gone.
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && !m.held_unsent, "held, but not takeable");
    assert!(s.run("mail.editDraft", &json!({"id": id})).is_err(), "Open Draft is refused");
    assert!(s.run("mail.cancelSend", &json!({"id": id})).is_err(), "Cancel Send is refused");
    let outbox = s.mailbox.folder_of_kind(a, FolderKind::Outbox).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().folder, outbox, "it stays in the Outbox, still held");
}

/// A 5xx refusal (#2347) is held but not takeable: the same message would be refused again.
#[test]
fn a_5xx_refusal_cannot_be_taken_back() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(&mut s, SyncResult { account: a, refused: vec![(id, "550 mailbox unavailable".into())], ..Default::default() });
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && !m.held_unsent, "a 5xx hold stores no takeable fact");
    assert!(s.run("mail.editDraft", &json!({"id": id})).is_err());
    assert!(s.run("mail.cancelSend", &json!({"id": id})).is_err());
}

/// A hold where a Bcc copy already went (an Encrypted send cut off part way) is never takeable.
#[test]
fn a_hold_with_a_bcc_copy_gone_is_not_takeable() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    s.mailbox.message_mut(id).unwrap().blind_sent = vec!["bo@example.org".into()];
    apply(
        &mut s,
        SyncResult { account: a, refused_unsent: vec![(id, "\"maya@@lumen\" isn't an address mail can be sent to".into())], ..Default::default() },
    );
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && !m.held_unsent, "part-sent: held but not takeable");
    assert!(s.run("mail.editDraft", &json!({"id": id})).is_err());
    assert!(s.run("mail.cancelSend", &json!({"id": id})).is_err());
}

/// Cancel Send takes back a message held with no recipient at all.
#[test]
fn cancel_send_takes_back_a_held_message_with_no_recipient() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    s.mailbox.message_mut(id).unwrap().to.clear();
    apply(&mut s, SyncResult { account: a, refused_unsent: vec![(id, "the message has no recipients".into())], ..Default::default() });
    assert!(s.mailbox.message(id).unwrap().held_unsent, "a no-recipient hold before handover is takeable");
    s.run("mail.cancelSend", &json!({"id": id})).unwrap();
    let drafts = s.mailbox.folder_of_kind(a, FolderKind::Drafts).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.folder, drafts, "Cancel Send moved it to Drafts");
    assert!(m.draft && m.held.is_empty() && !m.held_unsent);
}

/// Send Again clears the fact, so a lost answer on the next try is not takeable.
#[test]
fn send_again_then_a_lost_answer_is_not_takeable() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(
        &mut s,
        SyncResult { account: a, refused_unsent: vec![(id, "\"maya@@lumen\" isn't an address mail can be sent to".into())], ..Default::default() },
    );
    assert!(s.mailbox.message(id).unwrap().held_unsent);
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    assert!(!s.mailbox.message(id).unwrap().held_unsent, "Send Again clears the fact");
    // Handed over this time, the answer lost.
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && !m.held_unsent, "a lost answer is not takeable");
    assert!(s.run("mail.cancelSend", &json!({"id": id})).is_err());
    assert!(s.run("mail.editDraft", &json!({"id": id})).is_err());
}

/// Each guard of `held_recoverable` on its own: remove any one and one of these assertions flips.
#[test]
fn held_recoverable_needs_every_guard() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(
        &mut s,
        SyncResult { account: a, refused_unsent: vec![(id, "\"maya@@lumen\" isn't an address mail can be sent to".into())], ..Default::default() },
    );
    let base = s.mailbox.message(id).unwrap().clone();
    assert!(crate::cmd::send_later::held_recoverable(&s, &base), "the recoverable baseline");
    let mut m = base.clone();
    m.blind_sent = vec!["bo@example.org".into()];
    assert!(!crate::cmd::send_later::held_recoverable(&s, &m), "not once a Bcc copy went");
    let mut m = base.clone();
    m.sending = true;
    assert!(!crate::cmd::send_later::held_recoverable(&s, &m), "not while it is being sent");
    let mut m = base.clone();
    m.held.clear();
    assert!(!crate::cmd::send_later::held_recoverable(&s, &m), "not with no hold");
    let mut m = base;
    m.held_unsent = false;
    assert!(!crate::cmd::send_later::held_recoverable(&s, &m), "not without the stored fact");
}

/// The "nothing went" fact is the send path's, not a move's: when the server moves a held message
/// out of the Outbox and back in, it keeps its reason but is no longer takeable (#1686), so Open
/// Draft and Cancel Send can't leave a stale offer on a message the owner has filed elsewhere.
#[test]
fn a_held_message_moved_out_of_the_outbox_and_back_is_no_longer_takeable() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(
        &mut s,
        SyncResult { account: a, refused_unsent: vec![(id, "\"maya@@lumen\" isn't an address mail can be sent to".into())], ..Default::default() },
    );
    assert!(s.mailbox.message(id).unwrap().held_unsent, "takeable to start with");
    let m = s.mailbox.message(id).unwrap().clone();
    assert!(crate::cmd::send_later::held_recoverable(&s, &m), "and recoverable to start with");
    let drafts = s.mailbox.folder_of_kind(a, FolderKind::Drafts).unwrap();
    let outbox = s.mailbox.folder_of_kind(a, FolderKind::Outbox).unwrap();
    s.mailbox.move_message(id, drafts).unwrap();
    assert!(!s.mailbox.message(id).unwrap().held_unsent, "the fact goes when it leaves the Outbox");
    s.mailbox.move_message(id, outbox).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.held.is_empty() && !m.held_unsent, "held in place, but the fact did not come back");
    assert!(!crate::cmd::send_later::held_recoverable(&s, m), "so it is not takeable after the round trip");
    assert!(s.run("mail.editDraft", &json!({"id": id})).is_err(), "Open Draft is refused");
}

/// The fact is saved and loaded, is omitted when false, and an older file loads without it.
#[test]
fn the_fact_survives_save_and_load_and_an_older_file_has_none() {
    let m = Message { held: "held".into(), held_unsent: true, ..Default::default() };
    let json = serde_json::to_string(&m).unwrap();
    assert!(json.contains("heldUnsent"), "the fact is saved");
    let back: Message = serde_json::from_str(&json).unwrap();
    assert!(back.held_unsent, "and loaded");
    let old: Message = serde_json::from_str(r#"{"held":"held"}"#).unwrap();
    assert!(!old.held_unsent, "an older file loads without the fact (the safe side)");
    let plain = Message { held: "held".into(), ..Default::default() };
    assert!(!serde_json::to_string(&plain).unwrap().contains("heldUnsent"), "omitted when false");
}

/// What is in the account's folders that could be sent, or sent again: `(in the Outbox, in Drafts)`.
fn left_to_send(s: &Session, a: Id) -> (Vec<Id>, Vec<Id>) {
    let of = |kind| s.mailbox.folder_of_kind(a, kind).map(|f| s.mailbox.messages_in(f).map(|m| m.id).collect()).unwrap_or_default();
    (of(FolderKind::Outbox), of(FolderKind::Drafts))
}

/// Undo neither hides a message that may have gone nor makes a draft of it, which would be sent
/// again with nothing said; and Redo doesn't let it go.
#[test]
fn undo_and_redo_leave_a_message_that_may_have_gone_where_it_is() {
    for (saved, edited) in [(false, false), (true, false), (false, true)] {
        let (mut s, a) = imap();
        // (Adding the account is a step too, and undoing that takes its mail along.)
        s.history.clear();
        s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
        if saved {
            s.run("compose.saveDraft", &json!({})).unwrap();
        }
        let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
        if edited {
            s.run("mail.setSendTime", &json!({"id": id, "at": s.now() + 900})).unwrap();
        }
        apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
        let held = s.mailbox.message(id).unwrap().clone();
        for command in ["edit.undo", "edit.undo", "edit.redo", "edit.redo"] {
            let _ = s.run(command, &json!({}));
            let m = s.mailbox.message(id).map(|m| (m.folder, m.held.clone(), m.draft));
            assert_eq!(m, Some((held.folder, held.held.clone(), held.draft)), "{command}, saved: {saved}, edited: {edited}");
            assert_eq!(left_to_send(&s, a), (vec![id], vec![]), "{command}, saved: {saved}, edited: {edited}");
            assert!(to_send(&s, a).is_empty(), "{command}: held as before");
        }
    }
}

/// The same for the accounts that send in other ways.
#[test]
fn undo_leaves_a_message_that_may_have_gone_whichever_server_it_was_for() {
    for kind in [json!({"kind": "microsoft"}), json!({"kind": "exchange", "ews": {"url": "https://mail.example/EWS/Exchange.asmx"}})] {
        let mut s = Session::empty();
        let mut account = kind.clone();
        account["email"] = json!("ada@mail.example");
        let a = s.run("account.add", &account).unwrap()["id"].as_u64().unwrap();
        s.history.clear();
        s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
        s.run("compose.saveDraft", &json!({})).unwrap();
        let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
        s.mailbox.message_mut(id).unwrap().set_held(crate::cmd::graph_send::MAY_HAVE_GONE.into(), false);
        for command in ["edit.undo", "edit.redo"] {
            let steps = s.undo_steps_moved();
            s.run(command, &json!({})).unwrap();
            assert_ne!(s.undo_steps_moved(), steps, "{command}, {kind}: a step was taken");
            assert_eq!(left_to_send(&s, a), (vec![id], vec![]), "{command}, {kind}");
            assert!(!s.mailbox.message(id).unwrap().held.is_empty(), "{command}, {kind}");
        }
    }
}

/// A move back to the Outbox is undone, whatever came of sending it again since: it goes back to
/// where it was, and is still said to have gone perhaps.
#[test]
fn a_move_back_to_the_outbox_is_undone_with_the_doubt_kept() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(&mut s, SyncResult { account: a, refused_unsent: vec![(id, "the server said no".into())], ..Default::default() });
    let outbox = s.mailbox.message(id).unwrap().folder;
    s.run("mail.delete", &json!({"id": id})).unwrap();
    let deleted = s.mailbox.message(id).unwrap().folder;
    assert_ne!(deleted, outbox);
    s.run("mail.move", &json!({"id": id, "folder": outbox})).unwrap();
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    let doubt = s.mailbox.message(id).unwrap().held.clone();
    // (The send again, the move, the deletion; and the three once more.)
    let undone = [outbox, deleted, outbox].map(|folder| ("edit.undo", folder));
    let redone = [deleted, outbox, outbox].map(|folder| ("edit.redo", folder));
    for (command, folder) in undone.into_iter().chain(redone) {
        let steps = s.undo_steps_moved();
        s.run(command, &json!({})).unwrap();
        assert_ne!(s.undo_steps_moved(), steps, "{command}: a step was taken");
        let m = s.mailbox.message(id).unwrap();
        assert_eq!((m.folder, &m.held, m.held_unsent, m.draft), (folder, &doubt, false, false), "{command}");
        assert!(to_send(&s, a).is_empty(), "{command}");
    }
}

/// One that came into the Outbox from another account's folder stays with the account that may have
/// sent it: never one account's message in another's folder.
#[test]
fn a_message_that_may_have_gone_doesnt_go_back_to_another_account() {
    let (mut s, a) = imap();
    let other =
        s.run("account.add", &json!({"email": "bo@example.org", "incoming": {"host": "imap.bo.example"}, "outgoing": {"host": "smtp.bo.example"}}));
    let other = other.unwrap()["id"].as_u64().unwrap();
    let id = queued(&mut s, a);
    apply(&mut s, SyncResult { account: a, refused_unsent: vec![(id, "the server said no".into())], ..Default::default() });
    let outbox = s.mailbox.message(id).unwrap().folder;
    let inbox = s.mailbox.folder_of_kind(other, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().account, other);
    s.run("mail.move", &json!({"id": id, "folder": outbox})).unwrap();
    s.mailbox.message_mut(id).unwrap().set_held(crate::cmd::graph_send::MAY_HAVE_GONE.into(), false);
    for command in ["edit.undo", "edit.undo", "edit.redo", "edit.redo"] {
        s.run(command, &json!({})).unwrap();
        let m = s.mailbox.message(id).unwrap();
        assert_eq!(s.mailbox.folder(m.folder).unwrap().account, m.account, "{command}");
        assert!(crate::cmd::graph_send::may_have_gone(m), "{command}");
    }
}

/// Nor does the draft come back while the message is on its way.
#[test]
fn undo_gives_no_draft_back_of_a_message_being_sent() {
    let (mut s, a) = imap();
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
    s.run("compose.saveDraft", &json!({})).unwrap();
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    assert!(crate::cmd::graph_send::mark_sending(&mut s.mailbox, a, &[id]));
    let _ = s.run("edit.undo", &json!({}));
    assert_eq!(left_to_send(&s, a), (vec![id], vec![]));
    assert!(s.mailbox.message(id).unwrap().sending);
}

/// Everything that says a message may have gone is known by its beginning, a refusal isn't.
#[test]
fn a_message_that_may_have_gone_is_known_by_what_it_is_held_with() {
    use crate::cmd::graph_send::{MAY_HAVE_GONE, MAY_HAVE_GONE_BLIND, MAY_HAVE_GONE_JMAP, may_have_gone};
    let held = |why: &str| Message { held: why.into(), ..Default::default() };
    for why in [MAY_HAVE_GONE, MAY_HAVE_GONE_BLIND, MAY_HAVE_GONE_JMAP] {
        assert!(may_have_gone(&held(why)), "{why}");
    }
    assert!(!may_have_gone(&held("")));
    assert!(!may_have_gone(&held("It wasn't sent: 550 mailbox unavailable. Change it, or send it again.")));
    let some_went = Message { blind_sent: vec!["bo@example.org".into()], ..held("It wasn't sent: 550 mailbox unavailable.") };
    assert!(may_have_gone(&some_went));
}

/// A message the server refused went nowhere: undoing its send still gives the draft back.
#[test]
fn undo_still_gives_back_the_draft_of_a_refused_message() {
    let (mut s, a) = imap();
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
    s.run("compose.saveDraft", &json!({})).unwrap();
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    apply(&mut s, SyncResult { account: a, refused: vec![(id, "550 mailbox unavailable".into())], ..Default::default() });
    assert_eq!(left_to_send(&s, a), (vec![id], vec![]));
    s.run("edit.undo", &json!({})).unwrap();
    let (outbox, drafts) = left_to_send(&s, a);
    assert!(outbox.is_empty() && drafts.len() == 1, "{outbox:?} {drafts:?}");
}

/// What the owner does with a held message is undone as ever.
#[test]
fn undo_still_works_on_what_is_done_with_a_held_message() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    let outbox = s.mailbox.message(id).unwrap().folder;
    s.run("mail.flag", &json!({"id": id})).unwrap();
    let flagged = s.mailbox.message(id).unwrap().flag;
    s.run("edit.undo", &json!({})).unwrap();
    assert_ne!(s.mailbox.message(id).unwrap().flag, flagged, "the flag is undone");
    s.run("mail.delete", &json!({"id": id})).unwrap();
    assert_ne!(s.mailbox.message(id).map(|m| m.folder), Some(outbox));
    s.run("edit.undo", &json!({})).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(m.folder == outbox && !m.held.is_empty(), "back, and held");
    s.run("edit.redo", &json!({})).unwrap();
    assert_ne!(s.mailbox.message(id).map(|m| m.folder), Some(outbox), "deleted again");
}

/// Another draft, deleted before, comes back when its deletion is undone, whatever the send left.
#[test]
fn undo_gives_back_a_draft_that_another_step_deleted() {
    for doubtful in [true, false] {
        let (mut s, a) = imap();
        s.run("mail.new", &json!({"to": "bo@lumen.example", "subject": "Other", "account": a})).unwrap();
        s.run("compose.saveDraft", &json!({})).unwrap();
        s.run("compose.close", &json!({})).unwrap();
        let other = left_to_send(&s, a).1;
        assert_eq!(other.len(), 1);
        s.history.clear();
        s.run("mail.deletePermanently", &json!({"ids": other})).unwrap();
        assert!(left_to_send(&s, a).1.is_empty());
        s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
        s.run("compose.saveDraft", &json!({})).unwrap();
        let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
        if doubtful {
            apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
        } else {
            assert!(crate::cmd::graph_send::mark_sending(&mut s.mailbox, a, &[id]));
        }
        let steps = s.history.len();
        assert!(steps >= 2, "{steps}");
        for _ in 0..steps {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(left_to_send(&s, a), (vec![id], other.clone()), "undone, doubtful: {doubtful}");
        for _ in 0..steps {
            s.run("edit.redo", &json!({})).unwrap();
        }
        assert_eq!(left_to_send(&s, a), (vec![id], vec![]), "redone, doubtful: {doubtful}");
    }
}

/// A held message deleted for good goes again when that is redone.
#[test]
fn redo_deletes_a_message_that_may_have_gone_again() {
    let (mut s, a) = imap();
    let id = queued(&mut s, a);
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    s.history.clear();
    s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
    assert!(s.mailbox.message(id).is_none());
    s.run("edit.undo", &json!({})).unwrap();
    assert!(crate::cmd::graph_send::may_have_gone(s.mailbox.message(id).unwrap()));
    s.run("edit.redo", &json!({})).unwrap();
    assert!(s.mailbox.message(id).is_none());
    s.run("edit.undo", &json!({})).unwrap();
    assert!(crate::cmd::graph_send::may_have_gone(s.mailbox.message(id).unwrap()));
}

/// Refused, sent again, and then the answer was lost: Undo doesn't say again that it wasn't sent.
#[test]
fn undo_doesnt_call_a_message_refused_that_may_have_gone_since() {
    refused_then_lost(&[]);
    // Also when a Bcc recipient had their own copy before the refusal, and none since.
    refused_then_lost(&["ada@lumen.example"]);
}

/// What was done with it while it was refused is undone all the same, and it is held as it is now.
#[test]
fn undo_takes_a_flag_off_a_message_that_may_have_gone_since() {
    for how in ["unsure", "sending"] {
        let (mut s, a) = imap();
        let id = queued(&mut s, a);
        s.mailbox.message_mut(id).unwrap().set_held("550 mailbox unavailable".into(), true);
        s.history.clear();
        let marks = |s: &Session| s.mailbox.message(id).map(|m| (m.flag, m.categories.clone(), m.pinned)).unwrap();
        let was = marks(&s);
        s.run("mail.flag", &json!({"id": id})).unwrap();
        s.run("mail.categorize", &json!({"id": id, "category": "Red category"})).unwrap();
        s.run("mail.pin", &json!({"id": id})).unwrap();
        let done = marks(&s);
        assert!(was.0 != done.0 && was.1 != done.1 && was.2 != done.2, "{was:?} {done:?}");
        s.run("mail.sendAgain", &json!({"id": id})).unwrap();
        if how == "sending" {
            assert!(crate::cmd::graph_send::mark_sending(&mut s.mailbox, a, &[id]));
        } else {
            s.mailbox.message_mut(id).unwrap().set_held(crate::cmd::graph_send::MAY_HAVE_GONE.into(), false);
        }
        let state = |s: &Session| s.mailbox.message(id).map(|m| (m.folder, m.held.clone(), m.sending)).unwrap();
        let held = state(&s);
        for step in 0..4 {
            s.run("edit.undo", &json!({})).unwrap();
            assert_eq!(state(&s), held, "{how}, step {step}");
        }
        assert_eq!(marks(&s), was, "{how}: undone");
        for step in 0..4 {
            s.run("edit.redo", &json!({})).unwrap();
            assert_eq!(state(&s), held, "{how}, step {step}");
        }
        assert_eq!(marks(&s), done, "{how}: done again");
    }
}

fn refused_then_lost(had: &[&str]) {
    let (mut s, a) = imap();
    s.history.clear();
    s.run("mail.new", &json!({"to": "maya@lumen.example", "subject": "Hi", "account": a})).unwrap();
    s.run("compose.saveDraft", &json!({})).unwrap();
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    let had: Vec<String> = had.iter().map(|who| who.to_string()).collect();
    assert_eq!(crate::cmd::graph_send::note_blind_sent(&mut s.mailbox, a, id, &had), !had.is_empty());
    apply(&mut s, SyncResult { account: a, refused: vec![(id, "550 mailbox unavailable".into())], ..Default::default() });
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    assert!(s.mailbox.message(id).unwrap().held.is_empty());
    apply(&mut s, SyncResult { account: a, unsure: vec![id], ..Default::default() });
    let held = s.mailbox.message(id).unwrap().held.clone();
    for command in ["edit.undo", "edit.undo", "edit.redo", "edit.redo"] {
        let _ = s.run(command, &json!({}));
        assert_eq!(s.mailbox.message(id).map(|m| m.held.clone()), Some(held.clone()), "{command}");
        assert_eq!(left_to_send(&s, a), (vec![id], vec![]), "{command}");
    }
}
