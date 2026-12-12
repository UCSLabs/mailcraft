// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The message selected after the selected one leaves the list (deleted, archived, moved, sent to
//! Junk, snoozed) is read as one the owner steps to is (#2004, #2624): marked read when the
//! reading pane shows it and File › Options marks opened mail read, or once its seconds are up.

use mailcraft_model::{Address, Attachment, FolderKind, Id, Message};
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::{Session, sample};

/// Wednesday 2026-10-14 16:00 UTC.
fn now() -> i64 {
    DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The sample's Inbox with every message of it unread, and its rows from the top.
fn inbox() -> (Session, Vec<Id>) {
    let mut s = Session::at(sample::mailbox(now(), 0), now(), 0);
    run(&mut s, "folder.select", json!({"kind": "inbox"}));
    let rows: Vec<Id> = s.rows().iter().map(|r| r.id).collect();
    assert!(rows.len() >= 5, "the sample's Inbox has rows to walk");
    run(&mut s, "mail.markUnread", json!({"ids": rows}));
    assert!(rows.iter().all(|id| !read(&s, *id)));
    (s, rows)
}

fn read(s: &Session, id: Id) -> bool {
    s.mailbox.message(id).unwrap().read
}

#[test]
fn the_message_delete_goes_to_is_marked_read() {
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    assert!(read(&s, rows[2]), "a message clicked is read");
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(read(&s, rows[3]), "the message the reading pane shows now is read, as when it is clicked");
    assert!(!read(&s, rows[4]), "and only that one");
}

/// Every command that takes the selected message out of the list goes to the next one the same way.
#[test]
fn archive_move_junk_snooze_and_delete_for_good_do_the_same() {
    let commands: [(&str, fn(&Session) -> Value); 6] = [
        ("mail.delete", |_| json!({})),
        ("mail.deletePermanently", |_| json!({})),
        ("mail.archive", |_| json!({})),
        ("mail.junk", |_| json!({})),
        ("mail.move", |s| json!({"folder": s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Archive).unwrap()})),
        ("mail.snooze", |_| json!({"until": now() + 3600})),
    ];
    for (id, params) in commands {
        let (mut s, rows) = inbox();
        run(&mut s, "mail.select", json!({"id": rows[2]}));
        let params = params(&s);
        run(&mut s, id, params);
        assert_eq!(s.sel.messages, [rows[3]], "{id}");
        assert!(read(&s, rows[3]), "{id}: the message it goes to is read");
        assert!(!read(&s, rows[4]), "{id}: and only that one");
    }
    // Block Sender sends the message to Junk too.
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "junk.blockSender", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(read(&s, rows[3]), "junk.blockSender: the message it goes to is read");
}

#[test]
fn going_up_the_message_above_is_marked_read() {
    let (mut s, rows) = inbox();
    run(&mut s, "file.options", json!({"afterRemoval": "above"}));
    run(&mut s, "mail.select", json!({"id": rows[3]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[2]]);
    assert!(read(&s, rows[2]));
    assert!(!read(&s, rows[4]));
}

#[test]
fn several_messages_deleted_go_to_the_next_one_read() {
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"ids": [rows[1], rows[2]]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(read(&s, rows[3]));
    // One of two selected deleted by its id: the other, alone in the reading pane now, is read.
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"ids": [rows[1], rows[2]]}));
    assert!(!read(&s, rows[1]) && !read(&s, rows[2]), "two selected are in no reading pane");
    run(&mut s, "mail.delete", json!({"ids": [rows[1]]}));
    assert_eq!(s.sel.messages, [rows[2]]);
    assert!(read(&s, rows[2]));
}

/// In the Unread tab the message gone to is read, and stays listed while it is selected (#428), as
/// one clicked there does.
#[test]
fn in_the_unread_tab_the_message_gone_to_is_read_and_stays_listed() {
    let (mut s, rows) = inbox();
    run(&mut s, "view.filter", json!({"value": "unread"}));
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(read(&s, rows[3]));
    assert!(s.rows().iter().any(|r| r.id == rows[3]), "still listed while selected");
}

/// With File › Options waiting some seconds (#1757), the message gone to waits them, and the one
/// deleted waits no more.
#[test]
fn with_a_delay_the_message_gone_to_waits_its_seconds() {
    let (mut s, rows) = inbox();
    run(&mut s, "file.options", json!({"readDelay": 10}));
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    assert_eq!(s.read_waiting().map(|(id, _)| id), Some(rows[2]));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(!read(&s, rows[3]), "not marked before its seconds are up");
    assert_eq!(s.read_waiting().map(|(id, _)| id), Some(rows[3]), "it is the one that waits now");
    assert_eq!(run(&mut s, "mail.markShownRead", json!({})), json!({"marked": true}));
    assert!(read(&s, rows[3]));
    // Marked once its seconds were up, as one clicked is, it was no part of the Delete: Undo
    // brings the message deleted back and leaves that one read.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.sel.messages, [rows[2]]);
    assert!(read(&s, rows[3]));
}

/// A draft gone to is shown as a draft is, and never marked read.
#[test]
fn a_draft_gone_to_is_not_marked_read() {
    let mut s = Session::at(sample::mailbox(now(), 0), now(), 0);
    run(&mut s, "folder.select", json!({"kind": "drafts"}));
    let first = s.rows().first().map(|r| r.id).unwrap();
    let (account, folder) = s.mailbox.message(first).map(|m| (m.account, m.folder)).unwrap();
    let when = now() - 90 * 86_400;
    let older =
        Message { account, folder, draft: true, read: false, subject: "Half a thought".into(), date: when, received: when, ..Default::default() };
    let older = s.mailbox.add_message(older).unwrap();
    s.mailbox_changed();
    run(&mut s, "mail.select", json!({"id": first}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [older]);
    assert!(!read(&s, older));
}

#[test]
fn nothing_is_marked_when_options_say_not_or_the_pane_is_off() {
    // File › Options doesn't mark opened mail read.
    let (mut s, rows) = inbox();
    run(&mut s, "file.options", json!({"markReadOnOpen": false}));
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(!read(&s, rows[3]));
    // The reading pane is off: the message selected isn't shown.
    let (mut s, rows) = inbox();
    run(&mut s, "view.readingPane", json!({"value": "off"}));
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(!read(&s, rows[3]));
    assert_eq!(s.read_waiting(), None);
}

/// Delete that lands on a collapsed group's row (#929, #1318) marks nothing of the group read: the
/// row stands for no message, and the reading pane shows none.
#[test]
fn a_collapsed_groups_row_gone_to_marks_nothing_read() {
    let (mut s, _) = inbox();
    let rows = s.rows().to_vec();
    // A group whose heading has a message row right above it.
    let at = rows.iter().enumerate().skip(1).find(|(i, r)| r.group.is_some() && rows[i - 1].under.is_none()).map(|(i, _)| i).unwrap();
    let (above, group) = (rows[at - 1].id, rows[at].group.clone().unwrap());
    run(&mut s, "view.collapseGroup", json!({"group": group}));
    let head = s.rows().iter().find(|r| r.folded.is_some()).cloned().unwrap();
    run(&mut s, "mail.select", json!({"id": above}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [head.id]);
    assert!(s.on_collapsed_group());
    assert!(head.members.iter().all(|id| !read(&s, *id)), "nothing of the collapsed group is read");
}

/// Reply and Delete leaves the next message as it is: the reading pane shows the reply being written.
#[test]
fn reply_and_delete_leaves_the_next_message_unread() {
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    let r = run(&mut s, "mail.replyAndDelete", json!({}));
    assert_eq!(r["deleted"], true);
    assert!(s.compose.is_some());
    assert!(!read(&s, rows[3]));
}

/// The mark is no part of the Delete, as a click's is no step: Undo brings the message deleted
/// back, selected, and leaves the one gone to read, as it does with a delay; Redo deletes again.
#[test]
fn undo_brings_back_the_message_deleted_and_leaves_the_next_one_read() {
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "mail.delete", json!({}));
    assert!(read(&s, rows[3]));
    run(&mut s, "edit.undo", json!({}));
    let folder = s.view.folder;
    assert_eq!(s.mailbox.message(rows[2]).unwrap().folder, folder);
    assert_eq!(s.sel.messages, [rows[2]]);
    assert!(read(&s, rows[2]), "the message deleted is back as it was, read");
    assert!(read(&s, rows[3]), "the one Delete went to stays read");
    assert!(!read(&s, rows[4]));
    run(&mut s, "edit.redo", json!({}));
    assert_ne!(s.mailbox.message(rows[2]).unwrap().folder, folder);
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(read(&s, rows[3]));
}

/// A removal that leaves the selection alone (the trash icon of another row, by its id) leaves
/// the message waiting its seconds as it was: its wait doesn't start again.
#[test]
fn deleting_another_row_leaves_the_wait_alone() {
    let (mut s, rows) = inbox();
    run(&mut s, "file.options", json!({"readDelay": 10}));
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    let waiting = s.read_waiting();
    assert_eq!(waiting.map(|(id, _)| id), Some(rows[2]));
    run(&mut s, "mail.delete", json!({"ids": [rows[4]]}));
    assert_eq!(s.sel.messages, [rows[2]]);
    assert_eq!(s.read_waiting(), waiting, "the same wait, not one started again");
    assert!(!read(&s, rows[2]) && !read(&s, rows[3]));
}

/// The sample with an account of Ada's whose Inbox has a meeting request (Bo's) and, below it, a
/// message (unread), and File › Options set to delete a request once it is answered (#755).
fn request_and_next() -> (Session, Id, Id) {
    let mut s = Session::at(sample::mailbox(now(), 0), now(), 0);
    let added = run(&mut s, "account.add", json!({"email": "ada@example.org", "name": "Ada", "incoming": {"host": "imap.example.org"}}));
    let account = added["id"].as_u64().unwrap();
    s.prefs.delete_answered_requests = true;
    let folder = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:uid-2004\r\nSUMMARY:Design review\r\n\
               DTSTART:20261015T140000Z\r\nDTEND:20261015T150000Z\r\nORGANIZER;CN=Bo:mailto:bo@example.org\r\n\
               ATTENDEE;CN=Ada:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let (early, late) = (now() - 7_200, now() - 3_600);
    let request = Message {
        account,
        folder,
        message_id: "request-2004@example.org".into(),
        from: Address::new("Bo", "bo@example.org"),
        to: vec![Address::new("Ada", "ada@example.org")],
        subject: "Design review".into(),
        attachments: vec![Attachment::new("invite.ics", "text/calendar", ics.as_bytes().to_vec())],
        date: late,
        received: late,
        ..Default::default()
    };
    let request = s.mailbox.add_message(request).unwrap();
    let next = Message { account, folder, subject: "Minutes".into(), date: early, received: early, ..Default::default() };
    let next = s.mailbox.add_message(next).unwrap();
    s.mailbox_changed();
    run(&mut s, "folder.select", json!({"id": folder}));
    assert_eq!(s.rows().iter().map(|r| r.id).collect::<Vec<_>>(), [request, next]);
    run(&mut s, "mail.select", json!({"id": request}));
    assert!(!read(&s, next));
    (s, request, next)
}

/// A meeting request answered in the reading pane, deleted with its answer, goes to the next
/// message as Delete does: read.
#[test]
fn a_meeting_request_deleted_once_answered_goes_to_the_next_one_read() {
    let (mut s, request, next) = request_and_next();
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
    assert_eq!(answer["deleted"], true);
    assert_eq!(s.sel.messages, [next]);
    assert!(read(&s, next));
}

/// With another module in view (the request answered in a window of its own, the Calendar in the
/// main one), no reading pane shows the message gone to: it is not marked read.
#[test]
fn with_mail_out_of_view_the_message_gone_to_is_not_marked_read() {
    let (mut s, request, next) = request_and_next();
    run(&mut s, "view.calendar", json!({}));
    let answer = run(&mut s, "calendar.respond", json!({"message": request, "response": "accept"}));
    assert_eq!(answer["deleted"], true);
    assert_eq!(s.sel.messages, [next]);
    assert!(!read(&s, next));
    // A delete of the selected message by an agent or a script likewise.
    let (mut s, rows) = inbox();
    run(&mut s, "mail.select", json!({"id": rows[2]}));
    run(&mut s, "view.calendar", json!({}));
    run(&mut s, "mail.delete", json!({"ids": [rows[2]]}));
    assert_eq!(s.sel.messages, [rows[3]]);
    assert!(!read(&s, rows[3]));
}
