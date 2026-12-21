// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The conversation stacked in the reading pane (#1778): with Conversation Settings › Show Whole
//! Conversation in Reading Pane on (off by default: Outlook reads one message), the selected
//! message is read with the rest of its conversation, the others closed to a row unless they are
//! unread, a row opens its message where it is, and Expand All and Collapse All open and close
//! them all; with it off, or out of conversation view, the message is read alone with its
//! conversation's line.

use egui::PointerButton;
use mailcraft_model::{FolderKind, Id};
use serde_json::json;

use super::Place;
use super::view;
use crate::people_view::testing;

/// The window on the sample's Inbox in conversation view, the whole conversation shown in the
/// reading pane, with the "Release checklist" conversation selected and read: its newest message
/// (selected), the older one in the Inbox, and the reply in Sent Items.
fn release_checklist() -> (testing::Window, Id, Id, Id) {
    let (mut w, newer, older, reply) = release_checklist_as_outlook();
    w.state_mut().execute("view.conversationSettings", json!({"wholeConversation": true})).unwrap();
    w.run_steps(3);
    (w, newer, older, reply)
}

/// [`release_checklist`] as Outlook reads it: Show Whole Conversation off, as it is by default.
fn release_checklist_as_outlook() -> (testing::Window, Id, Id, Id) {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    w.state_mut().execute("folder.select", json!({"kind": "inbox"})).unwrap();
    w.state_mut().execute("view.conversations", json!({"value": true})).unwrap();
    w.run_steps(3);
    let row = w.state_mut().session.rows().iter().find(|r| r.members.len() == 2).cloned().unwrap();
    let s = &w.state().session;
    let sent = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Sent).unwrap();
    let reply = s.mailbox.conversation(row.id).into_iter().find(|id| s.mailbox.message(*id).unwrap().folder == sent).unwrap();
    let older = row.members.iter().copied().find(|id| *id != row.id).unwrap();
    w.state_mut().execute("mail.markRead", json!({"ids": [row.id, older, reply]})).unwrap();
    click(&mut w, "message", row.id);
    (w, row.id, older, reply)
}

fn click(w: &mut testing::Window, kind: &str, id: Id) {
    let pos = w.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id} drawn")).center();
    testing::click(w, pos, PointerButton::Primary, 1);
    w.run_steps(3);
}

fn drawn(w: &testing::Window, kind: &str, id: Id) -> bool {
    w.state().hit.rect(kind, id).is_some_and(|r| r.is_positive())
}

/// Whether `id`'s body is laid out at `place`.
fn laid_out(w: &testing::Window, place: Place, id: Id) -> bool {
    view::kept_at(&w.ctx, place, id, |_, _| ()).is_some()
}

#[test]
fn the_selected_message_is_read_with_its_conversation_the_others_closed() {
    let (w, newer, older, reply) = release_checklist();
    assert_eq!(w.state().session.sel.focus(), Some(newer));
    // The selected one whole, in the pane's own place; the others a row each, oldest first.
    assert!(laid_out(&w, Place::Pane, newer));
    for id in [older, reply] {
        assert!(drawn(&w, "conversationRow", id), "no row for {id}");
        assert!(!drawn(&w, "conversationCard", id));
        assert!(!laid_out(&w, Place::Thread(id), id));
    }
    // The line of buttons that jump to another message is not needed: they are all here.
    assert!(!drawn(&w, "conversationMessage", older));
    assert!(drawn(&w, "conversationExpandAll", 0) && drawn(&w, "conversationCollapseAll", 0));
}

#[test]
fn a_row_opens_its_message_where_it_is_and_leaves_the_selection_alone() {
    let (mut w, newer, older, reply) = release_checklist();
    click(&mut w, "conversationRow", older);
    w.run_steps(3);
    assert!(drawn(&w, "conversationCard", older));
    assert!(laid_out(&w, Place::Thread(older), older));
    assert!(drawn(&w, "conversationRow", reply));
    assert_eq!(w.state().session.sel.messages, [newer]);
    assert!(laid_out(&w, Place::Pane, newer));
}

#[test]
fn expand_all_and_collapse_all_open_and_close_every_message_but_the_selected_one() {
    let (mut w, newer, older, reply) = release_checklist();
    click(&mut w, "conversationExpandAll", 0);
    w.run_steps(3);
    for id in [older, reply] {
        assert!(drawn(&w, "conversationCard", id), "{id} not open");
        assert!(!drawn(&w, "conversationRow", id));
    }
    click(&mut w, "conversationCollapseAll", 0);
    for id in [older, reply] {
        assert!(drawn(&w, "conversationRow", id), "{id} not closed");
    }
    assert!(laid_out(&w, Place::Pane, newer));
    assert!(!drawn(&w, "conversationRow", newer));
}

#[test]
fn a_message_not_read_yet_is_open_unless_the_owner_closed_it() {
    let (mut w, _, older, reply) = release_checklist();
    w.state_mut().execute("mail.markUnread", json!({"ids": [older]})).unwrap();
    w.run_steps(3);
    assert!(drawn(&w, "conversationCard", older));
    assert!(drawn(&w, "conversationRow", reply));
    // Marked unread while it is on screen, it stays so until it is selected again.
    assert!(!w.state().session.mailbox.message(older).unwrap().read);
    click(&mut w, "conversationCollapseAll", 0);
    assert!(drawn(&w, "conversationRow", older));
}

#[test]
fn by_default_the_message_is_read_alone_as_outlook_reads_it() {
    let (w, newer, older, reply) = release_checklist_as_outlook();
    assert!(!w.state().session.view.whole_conversation);
    assert!(laid_out(&w, Place::Pane, newer));
    assert!(!drawn(&w, "conversationRow", older) && !drawn(&w, "conversationRow", reply));
    assert!(!drawn(&w, "conversationExpandAll", 0));
    assert!(drawn(&w, "conversationMessage", older));
}

#[test]
fn turning_the_setting_on_turns_conversation_view_on_and_off_leaves_it() {
    let mut w = testing::window("view.mail");
    let a = w.state_mut();
    a.execute("view.conversations", json!({"value": false})).unwrap();
    let on = a.execute("view.conversationSettings", json!({"wholeConversation": true})).unwrap();
    assert_eq!(on, json!({"wholeConversation": true, "conversations": true}));
    let off = a.execute("view.conversationSettings", json!({"wholeConversation": false})).unwrap();
    assert_eq!(off, json!({"wholeConversation": false, "conversations": true}));
    // Without params it says the settings and changes nothing.
    assert_eq!(a.execute("view.conversationSettings", json!({})).unwrap(), off);
}

#[test]
fn out_of_conversation_view_the_message_is_read_alone() {
    let (mut w, newer, older, _) = release_checklist();
    w.state_mut().execute("view.conversations", json!({"value": false})).unwrap();
    w.state_mut().execute("mail.select", json!({"id": newer})).unwrap();
    w.run_steps(3);
    assert!(!drawn(&w, "conversationRow", older));
    assert!(!drawn(&w, "conversationExpandAll", 0));
    // Its conversation's line, to go to the others.
    assert!(drawn(&w, "conversationMessage", older));
}

#[test]
fn a_selection_command_naming_a_stacked_message_wrongly_is_refused() {
    let (mut w, _, older, _) = release_checklist();
    assert!(w.state_mut().execute("ui.copySelection", json!({"thread": "x"})).is_err());
    assert!(w.state_mut().execute("ui.copySelection", json!({"thread": -1})).is_err());
    // Nothing selected in it: nothing to copy, and no harm.
    let _ = w.state_mut().execute("ui.copySelection", json!({"thread": older}));
}

/// How many things the body of `id` at `place` is laid out as.
fn laid_items(w: &testing::Window, place: Place, id: Id) -> usize {
    view::kept_at(&w.ctx, place, id, |laid, _| laid.items.len()).unwrap_or(0)
}

#[test]
fn a_click_on_the_line_of_who_sent_it_closes_a_message_and_its_row_opens_it_again() {
    let (mut w, newer, older, _) = release_checklist();
    click(&mut w, "conversationRow", older);
    assert!(drawn(&w, "conversationCard", older));
    click(&mut w, "conversationHeader", older);
    assert!(drawn(&w, "conversationRow", older) && !drawn(&w, "conversationCard", older));
    click(&mut w, "conversationRow", older);
    assert!(drawn(&w, "conversationCard", older));
    // The selected one closes too, and stays selected.
    click(&mut w, "conversationHeader", newer);
    assert!(drawn(&w, "conversationRow", newer));
    assert_eq!(w.state().session.sel.messages, [newer]);
    click(&mut w, "conversationRow", newer);
    assert!(laid_out(&w, Place::Pane, newer) && !drawn(&w, "conversationRow", newer));
}

#[test]
fn the_earlier_messages_a_reply_quotes_are_left_out_until_asked_for() {
    let (mut w, _, _, reply) = release_checklist();
    // The reply in Sent Items carries the message it answers under "-----Original Message-----".
    click(&mut w, "conversationRow", reply);
    w.run_steps(3);
    assert!(drawn(&w, "conversationQuoted", reply), "no quoted-text line");
    let trimmed = laid_items(&w, Place::Thread(reply), reply);
    click(&mut w, "conversationQuoted", reply);
    w.run_steps(5);
    let whole = laid_items(&w, Place::Thread(reply), reply);
    assert!(whole > trimmed && trimmed > 0, "{trimmed} then {whole}");
    click(&mut w, "conversationQuoted", reply);
    w.run_steps(5);
    assert_eq!(laid_items(&w, Place::Thread(reply), reply), trimmed);
}

#[test]
fn read_alone_a_reply_shows_what_it_quotes() {
    let (mut w, _, _, reply) = release_checklist_as_outlook();
    w.state_mut().execute("mail.select", json!({"id": reply})).unwrap();
    w.run_steps(5);
    assert!(!drawn(&w, "conversationQuoted", reply));
    let doc = view::current_doc(&w.ctx, Place::Pane, reply).unwrap();
    assert!(doc.history.is_some(), "the reply has history to leave out");
    let text = laid_text(&w, Place::Pane, reply);
    assert!(text.contains("Freeze the main branch Tuesday noon"), "the quoted history isn't laid out: {text}");
}

/// Frames enough for a column of the most messages shown whole to have made all their bodies.
const FRAMES_TO_OPEN: usize = super::conversation_state::MAX_OPEN / super::conversation::NEW_BODIES_PER_FRAME + 3;

#[test]
fn a_column_of_many_large_messages_opens_over_a_few_frames() {
    use super::conversation::NEW_BODIES_PER_FRAME;
    use super::conversation_state::MAX_OPEN;
    let (mut w, ids) = long_conversation(60, None);
    let focus = *ids.last().unwrap();
    w.state_mut().execute("mail.select", json!({"id": focus})).unwrap();
    // Each frame makes the selected message's body and at most NEW_BODIES_PER_FRAME others;
    // the rest wait as their rows.
    let mut made = view::docs_made(&w.ctx);
    let mut frames = 0;
    let laid = |w: &testing::Window| ids.iter().filter(|id| laid_out(w, Place::Thread(**id), **id)).count();
    while laid(&w) < MAX_OPEN {
        w.step();
        frames += 1;
        let now = view::docs_made(&w.ctx);
        assert!(now - made <= NEW_BODIES_PER_FRAME + 1, "{} bodies made in one frame", now - made);
        made = now;
        assert!(frames <= FRAMES_TO_OPEN, "only {} of {MAX_OPEN} bodies made after {frames} frames", laid(&w));
    }
    // None waits as its row any more, and the selected message is where the column was scrolled
    // to, in view, though all that came in above it pushed it down.
    w.run_steps(2);
    let waiting = ids.iter().filter(|id| w.state().hit.rect("conversationRow", **id).is_some_and(|r| r.is_positive())).count();
    assert_eq!(waiting, 0, "rows still drawn in view");
    assert!(laid_out(&w, Place::Pane, focus));
    assert!(drawn(&w, "conversationHeader", focus), "the selected message was scrolled out of view");
}

/// The text of the body of `id` at `place`, as far as it is laid out.
fn laid_text(w: &testing::Window, place: Place, id: Id) -> String {
    use super::layout::ItemKind;
    view::kept_at(&w.ctx, place, id, |laid, _| {
        laid.items.iter().filter_map(|i| if let ItemKind::Text(t) = &i.kind { Some(t.job.text.clone()) } else { None }).collect::<Vec<_>>().join(
            "
",
        )
    })
    .unwrap_or_default()
}

#[test]
fn every_open_message_in_a_long_column_keeps_its_unreadable_answer() {
    use super::conversation_state::MAX_OPEN;
    let (mut w, ids) = long_conversation(60, None);
    w.state_mut().execute("mail.select", json!({"id": *ids.last().unwrap()})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    let open = ids.iter().filter(|id| w.state().hit.rect("conversationCard", **id).is_some()).count();
    assert_eq!(open, MAX_OPEN);
    // Each frame looks the selected message and every open card up: none is looked for again.
    let key = egui::Id::unique(super::UNREADABLE_KEY);
    let kept = |w: &testing::Window| w.ctx.data(|d| d.get_temp::<Vec<(egui::Id, bool)>>(key)).unwrap_or_default();
    let before = kept(&w);
    assert_eq!(before.len(), MAX_OPEN + 1, "one answer for each message shown whole");
    w.run_steps(3);
    assert_eq!(kept(&w), before, "an answer was looked for again");
    assert!(before.len() <= super::unreadable_kept(w.state().windows.len()));
}

#[test]
fn selecting_reads_the_selected_message_alone_stacked_or_not() {
    let (mut w, newer, older, reply) = release_checklist_as_outlook();
    let read = |w: &testing::Window, id: Id| w.state().session.mailbox.message(id).unwrap().read;
    // Read alone (the default), only the selected one is read.
    w.state_mut().execute("mail.markUnread", json!({"ids": [newer, older, reply]})).unwrap();
    w.state_mut().execute("mail.select", json!({"id": newer})).unwrap();
    assert!(read(&w, newer) && !read(&w, older) && !read(&w, reply));
    // Stacked, the same: the others wait for the owner to open them or scroll to them.
    w.state_mut().execute("mail.markUnread", json!({"ids": [newer]})).unwrap();
    w.state_mut().execute("view.conversationSettings", json!({"wholeConversation": true})).unwrap();
    w.state_mut().execute("mail.select", json!({"id": newer})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    assert!(read(&w, newer) && !read(&w, older) && !read(&w, reply));
    assert!(drawn(&w, "conversationCard", older) && drawn(&w, "conversationCard", reply), "a message not read yet is closed");
    // And File › Options can say opening a message doesn't read it.
    w.state_mut().execute("mail.markUnread", json!({"ids": [newer]})).unwrap();
    w.state_mut().execute("file.options", json!({"markReadOnOpen": false})).unwrap();
    w.state_mut().execute("mail.select", json!({"id": newer})).unwrap();
    assert!(!read(&w, newer));
}

#[test]
fn arrowing_past_a_conversation_leaves_its_other_messages_unread() {
    let (mut w, newer, older, reply) = release_checklist();
    let read = |w: &testing::Window, id: Id| w.state().session.mailbox.message(id).unwrap().read;
    w.state_mut().execute("mail.markUnread", json!({"ids": [newer, older, reply]})).unwrap();
    // The list's rows, top to bottom: the key that goes from a neighbour onto the conversation,
    // and on past it.
    let rows: Vec<Id> = w.state_mut().session.rows().iter().filter(|r| r.copy == 0 && r.under.is_none()).map(|r| r.id).collect();
    let at = rows.iter().position(|id| *id == newer).unwrap();
    let (from, toward) = if at > 0 { (rows[at - 1], egui::Key::ArrowDown) } else { (rows[at + 1], egui::Key::ArrowUp) };
    click(&mut w, "message", from);
    testing::key(&mut w, toward);
    w.run_steps(FRAMES_TO_OPEN);
    assert_eq!(w.state().session.sel.focus(), Some(newer));
    // Its other messages are shown, not read yet, and stay so.
    assert!(drawn(&w, "conversationCard", older) && drawn(&w, "conversationCard", reply));
    assert!(read(&w, newer) && !read(&w, older) && !read(&w, reply), "a message shown but not opened was read");
    testing::key(&mut w, toward);
    w.run_steps(3);
    assert_ne!(w.state().session.sel.focus(), Some(newer));
    assert!(!read(&w, older) && !read(&w, reply), "passing over the conversation read it");
}
#[test]
fn the_selected_message_is_listed_however_long_its_conversation() {
    use super::conversation_state::{MAX_STACKED, listed};
    let thread: Vec<Id> = (1..=250).collect();
    // The newest, when the selected one is among them.
    let newest = listed(&thread, 240);
    assert_eq!((newest.len(), newest.first(), newest.last()), (MAX_STACKED, Some(&51), Some(&250)));
    // The oldest selected: it, then the newest but one, oldest first.
    let oldest = listed(&thread, 1);
    assert_eq!((oldest.len(), oldest.first(), oldest.get(1), oldest.last()), (MAX_STACKED, Some(&1), Some(&52), Some(&250)));
    assert_eq!(listed(&thread[..5], 3), thread[..5].to_vec());
}

#[test]
fn the_layouts_of_many_stacked_messages_are_kept_from_frame_to_frame() {
    use std::sync::Arc;
    let ctx = egui::Context::default();
    let message = |id: Id| {
        Arc::new(mailcraft_model::Message { id, body: mailcraft_model::Body { text: format!("Message {id}"), html: None }, ..Default::default() })
    };
    let messages: Vec<_> = (1..=super::conversation_state::MAX_OPEN as Id + 1).map(message).collect();
    // Every message the column shows whole, frame after frame: each one's blocks are made once.
    for _ in 0..3 {
        for m in &messages {
            let _ = view::doc(&ctx, m, Place::Thread(m.id));
        }
    }
    assert_eq!(view::docs_made(&ctx), messages.len());
    // And what is kept for the column is bounded.
    let more: Vec<_> = (1_000..1_000 + 2 * super::view::KEPT_IN_STACK as Id).map(message).collect();
    for m in &more {
        let _ = view::doc(&ctx, m, Place::Thread(m.id));
    }
    assert!(view::kept_count(&ctx) <= super::view::KEPT_IN_STACK);
}

#[test]
fn the_column_state_follows_its_rules_without_a_window() {
    use super::conversation_state::{MAX_OPEN, Open};
    let read = |id: Id| mailcraft_model::Message { id, read: true, ..Default::default() };
    let unread = |id: Id| mailcraft_model::Message { id, read: false, ..Default::default() };
    let messages: Vec<mailcraft_model::Message> = (1..=60).map(|id| if id == 3 { unread(id) } else { read(id) }).collect();
    let find = |id: Id| messages.iter().find(|m| m.id == id);
    let thread: Vec<Id> = (1..=60).collect();
    // Afresh for message 60: it and the unread one are shown whole.
    let mut open = Open::for_frame(None, 60, 1);
    assert_eq!(open.shown_whole(&thread, find), std::collections::HashSet::from([60, 3]));
    // Opened by the owner, then closed, kept into the next frames.
    open.open(10);
    assert!(open.shown_whole(&thread, find).contains(&10));
    open.close(10);
    let mut open = Open::for_frame(Some(open), 60, 2);
    assert!(!open.shown_whole(&thread, find).contains(&10));
    // Expand All: the selected one and MAX_OPEN others, the newest.
    open.expand_all(&thread);
    let whole = open.shown_whole(&thread, find);
    assert_eq!(whole.len(), MAX_OPEN + 1);
    assert!(whole.contains(&59) && !whole.contains(&1));
    // Collapse All: the selected one alone, even the unread one closed.
    open.collapse_all(&thread);
    assert_eq!(open.shown_whole(&thread, find), std::collections::HashSet::from([60]));
    // Quoted text, on and off.
    open.toggle_quoted(60);
    assert!(open.quoted(60));
    open.toggle_quoted(60);
    assert!(!open.quoted(60));
    // Scrolled by the owner: only when the column moves after it was scrolled to the selected
    // message, and not by a fraction of a point.
    assert!(!open.scrolled_by_owner());
    open.note_offset(400.0);
    open.note_offset(400.3);
    assert!(!open.scrolled_by_owner());
    open.note_offset(250.0);
    assert!(open.scrolled_by_owner());
    // Off screen for a frame: afresh, what the owner closed and scrolled forgotten.
    let open = Open::for_frame(Some(open), 60, 9);
    assert_eq!(open.shown_whole(&thread, find), std::collections::HashSet::from([60, 3]));
    assert!(!open.scrolled_by_owner());
    // Another message selected: afresh.
    let open = Open::for_frame(Some(open), 59, 10);
    assert_eq!(open.shown_whole(&thread, find), std::collections::HashSet::from([59, 3]));
    // File › Options waits 5 seconds: what the owner opened is to be read, the rest only once the
    // column is scrolled, each after 5 seconds in view without a break.
    let mut open = Open::for_frame(Some(open), 59, 11);
    open.ask(4);
    assert_eq!(open.readable(&[3, 4]), vec![4]);
    assert_eq!(open.due(&[4], 10.0, 5.0).0, Vec::<Id>::new());
    let (due, next) = open.due(&[4], 14.0, 5.0);
    assert!(due.is_empty() && next.is_some_and(|d| (d.as_secs_f64() - 1.0).abs() < 0.01), "{next:?}");
    // Out of view a moment: it starts again.
    open.due(&[], 14.5, 5.0);
    assert!(open.due(&[4], 15.0, 5.0).0.is_empty() && open.due(&[4], 19.9, 5.0).0.is_empty());
    assert_eq!(open.due(&[4], 20.0, 5.0).0, vec![4]);
    // Read, it is asked for no more; closed, neither.
    assert!(open.readable(&[4]).is_empty());
    open.ask(5);
    open.close(5);
    assert!(open.readable(&[5]).is_empty());
    // Scrolled: everything in view is to be read; out of sight, every count starts again.
    open.note_offset(0.0);
    open.note_offset(90.0);
    assert_eq!(open.readable(&[3, 6]), vec![3, 6]);
    open.due(&[3], 30.0, 5.0);
    open.stop_waiting();
    assert!(open.due(&[3], 35.0, 5.0).0.is_empty() && open.due(&[3], 40.0, 5.0).0 == vec![3]);
}

/// A window on a mailbox whose Inbox holds one conversation of `n` messages, none read, linked
/// by their headers, oldest first; `long` makes one message's text far longer than a frame lays
/// out. Show Whole Conversation is on, and nothing is selected yet. The ids, oldest first.
fn long_conversation(n: u64, long: Option<u64>) -> (testing::Window, Vec<Id>) {
    use mailcraft_model::{Address, Body, Mailbox, Message};
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mailbox.inbox().unwrap();
    let mut ids = Vec::new();
    for i in 1..=n {
        let text = if Some(i) == long {
            "A line of the long message, again and again.
"
            .repeat(20_000)
        } else {
            format!("Message {i}.")
        };
        let m = Message {
            folder: inbox,
            subject: if i == 1 { "Plan".into() } else { "RE: Plan".into() },
            message_id: format!("<m{i}@example.org>"),
            in_reply_to: if i == 1 { String::new() } else { format!("<m{}@example.org>", i - 1) },
            references: (1..i).map(|j| format!("<m{j}@example.org>")).rev().take(30).collect::<Vec<_>>().into_iter().rev().collect(),
            from: Address { name: format!("Sender {i}"), email: format!("s{i}@example.org") },
            date: 1_791_000_000 + i as i64 * 60,
            body: Body { text, html: None },
            read: false,
            ..Default::default()
        };
        ids.push(mailbox.add_message(m).unwrap());
    }
    let mut app = crate::MailApp::new(mailcraft_engine::Session::at(mailbox, 1_791_993_600, 0), crate::Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.execute("view.conversationSettings", json!({"wholeConversation": true})).unwrap();
    app.execute("view.sort", json!({"by": "date"})).unwrap();
    (super::tests::window(app, (1280.0, 900.0)), ids)
}

#[test]
fn a_message_scrolled_into_view_is_read_and_one_out_of_view_is_not() {
    use super::conversation_state::MAX_OPEN;
    let (mut w, ids) = long_conversation(60, None);
    let newest = *ids.last().unwrap();
    w.state_mut().execute("mail.select", json!({"id": newest})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    let read = |w: &testing::Window, id: Id| w.state().session.mailbox.message(id).unwrap().read;
    let in_view = |w: &testing::Window| -> Vec<Id> { ids.iter().copied().filter(|id| *id != newest && drawn(w, "conversationCard", *id)).collect() };
    // Selected, the newest alone is read, though others are in view above it.
    assert!(read(&w, newest));
    assert!(!in_view(&w).is_empty(), "nothing else in view to begin with");
    assert!(ids.iter().filter(|id| **id != newest).all(|id| !read(&w, *id)), "a message only shown was read");
    // The owner scrolls up a little: what is in view then is read, and stays open.
    let pane = w.state().hit.rect("conversationExpandAll", 0).unwrap().center() + egui::vec2(0.0, 200.0);
    w.event(egui::Event::PointerMoved(pane));
    wheel(&mut w, 300.0);
    w.run_steps(3);
    let seen = in_view(&w);
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|id| read(&w, *id)), "a message in view after scrolling isn't read");
    assert!(seen.iter().all(|id| drawn(&w, "conversationCard", *id)), "a message read in view was closed");
    // What the owner hasn't scrolled to stays unread: the oldest of those shown whole, and the
    // rows above them.
    assert!(!read(&w, ids[ids.len() - MAX_OPEN - 1]) && !read(&w, ids[0]));
    // A row opened is read too: the oldest, at the top of the column.
    for _ in 0..40 {
        wheel(&mut w, 2_000.0);
    }
    w.run_steps(3);
    assert!(!read(&w, ids[0]), "a row was read before it was opened");
    click(&mut w, "conversationRow", ids[0]);
    assert!(read(&w, ids[0]));
}

/// The window's clock (egui's seconds); its frames are a quarter of a second apart.
fn clock(w: &testing::Window) -> f64 {
    w.ctx.input(|i| i.time)
}

/// Frames until the window's clock reaches `t`.
fn run_until(w: &mut testing::Window, t: f64) {
    while clock(w) < t {
        w.step();
    }
}

#[test]
fn with_file_options_waiting_a_message_in_view_is_read_after_its_seconds() {
    // File › Options waits 5 seconds.
    let (mut w, ids) = long_conversation(60, None);
    w.state_mut().execute("file.options", json!({"readDelay": 5})).unwrap();
    let newest = *ids.last().unwrap();
    let selected = clock(&w);
    w.state_mut().execute("mail.select", json!({"id": newest})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    let read = |w: &testing::Window, id: Id| w.state().session.mailbox.message(id).unwrap().read;
    let in_view = |w: &testing::Window| -> Vec<Id> { ids.iter().copied().filter(|id| *id != newest && drawn(w, "conversationCard", *id)).collect() };
    // The selected message waits too, as it does read alone (`mail.markShownRead`).
    run_until(&mut w, selected + 4.0);
    assert!(!read(&w, newest), "the selected message was read before its seconds");
    run_until(&mut w, selected + 6.0);
    assert!(read(&w, newest), "the selected message wasn't read after its seconds");
    // Scrolled into view: not read at once, but after 5 seconds there.
    let pane = w.state().hit.rect("conversationExpandAll", 0).unwrap().center() + egui::vec2(0.0, 200.0);
    w.event(egui::Event::PointerMoved(pane));
    let scrolled = clock(&w);
    wheel(&mut w, 300.0);
    w.step();
    let seen = in_view(&w);
    assert!(!seen.is_empty());
    run_until(&mut w, scrolled + 4.0);
    assert_eq!(in_view(&w), seen);
    assert!(seen.iter().all(|id| !read(&w, *id)), "a message was read after 4 seconds in view");
    run_until(&mut w, scrolled + 6.0);
    assert!(seen.iter().all(|id| read(&w, *id)), "a message 5 seconds in view isn't read");
    // A row opened waits as well, in view, with no scrolling of its own.
    for _ in 0..40 {
        wheel(&mut w, 2_000.0);
    }
    w.run_steps(3);
    assert!(!read(&w, ids[0]));
    click(&mut w, "conversationRow", ids[0]);
    let opened = clock(&w);
    assert!(drawn(&w, "conversationCard", ids[0]));
    assert!(!read(&w, ids[0]), "a row opened was read before its seconds");
    run_until(&mut w, opened + 6.0);
    assert!(read(&w, ids[0]), "a row opened and in view 5 seconds isn't read");
}

#[test]
fn with_file_options_waiting_a_message_scrolled_past_in_time_stays_unread() {
    let (mut w, ids) = long_conversation(60, None);
    w.state_mut().execute("file.options", json!({"readDelay": 5})).unwrap();
    let newest = *ids.last().unwrap();
    w.state_mut().execute("mail.select", json!({"id": newest})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    let read = |w: &testing::Window, id: Id| w.state().session.mailbox.message(id).unwrap().read;
    let in_view = |w: &testing::Window| -> Vec<Id> { ids.iter().copied().filter(|id| *id != newest && drawn(w, "conversationCard", *id)).collect() };
    let pane = w.state().hit.rect("conversationExpandAll", 0).unwrap().center() + egui::vec2(0.0, 200.0);
    w.event(egui::Event::PointerMoved(pane));
    // Two seconds in view, then scrolled to the top, out of view, for good.
    let scrolled = clock(&w);
    wheel(&mut w, 300.0);
    run_until(&mut w, scrolled + 2.0);
    let passed = in_view(&w);
    assert!(!passed.is_empty());
    for _ in 0..40 {
        wheel(&mut w, 2_000.0);
    }
    let left = clock(&w);
    run_until(&mut w, left + 10.0);
    let gone: Vec<Id> = passed.iter().copied().filter(|id| !in_view(&w).contains(id)).collect();
    assert!(!gone.is_empty(), "nothing left the view");
    assert!(gone.iter().all(|id| !read(&w, *id)), "a message scrolled past in 2 seconds was read");
    // Back in view at once (to the bottom in one turn of the wheel), its seconds start again.
    let back = clock(&w);
    wheel(&mut w, -100_000.0);
    w.step();
    let again: Vec<Id> = gone.iter().copied().filter(|id| in_view(&w).contains(id)).collect();
    assert!(!again.is_empty(), "nothing came back into view");
    run_until(&mut w, back + 3.5);
    assert!(again.iter().all(|id| !read(&w, *id)), "a message was read before 5 seconds in view at once");
    run_until(&mut w, back + 6.0);
    assert!(again.iter().all(|id| read(&w, *id)), "a message back in view 5 seconds isn't read");
}

/// The mouse wheel turned over the window, `up` points towards the top, then a frame.
fn wheel(w: &mut testing::Window, up: f32) {
    w.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, up),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    });
    w.run_steps(1);
}
#[test]
fn a_stacked_body_longer_than_a_frame_lays_out_to_its_end_with_many_open() {
    use super::conversation_state::MAX_OPEN;
    // 60 messages, none read: selecting the newest opens it and MAX_OPEN others, one of them far
    // longer than a frame lays out.
    let (mut w, ids) = long_conversation(60, Some(55));
    let long = ids[54];
    w.state_mut().execute("mail.select", json!({"id": *ids.last().unwrap()})).unwrap();
    let done = |w: &testing::Window| view::kept_at(&w.ctx, Place::Thread(long), long, |laid, _| laid.done).unwrap_or(false);
    w.step();
    assert!(!done(&w), "the body was meant to need more than a frame");
    let mut frames = 1;
    while !done(&w) && frames < 400 {
        w.step();
        frames += 1;
    }
    assert!(done(&w), "the long body was still being laid out after {frames} frames");
    let open = ids.iter().filter(|id| w.state().hit.rect("conversationCard", **id).is_some()).count();
    assert_eq!(open, MAX_OPEN, "every message read on opening is shown whole");
}

#[test]
fn a_selection_holds_in_every_body_with_49_open() {
    use super::conversation_state::MAX_OPEN;
    // 60 messages, none read: selecting the newest shows it and MAX_OPEN others whole.
    let (mut w, ids) = long_conversation(60, None);
    w.state_mut().execute("mail.select", json!({"id": *ids.last().unwrap()})).unwrap();
    w.run_steps(3);
    let open: Vec<Id> = ids.iter().copied().filter(|id| w.state().hit.rect("conversationCard", *id).is_some()).collect();
    assert_eq!(open.len(), MAX_OPEN);
    // Text selected in each in turn, frames going by: every one is still known, and selected.
    for id in &open {
        w.state_mut().execute("ui.selectAllInMessage", json!({"thread": id})).unwrap_or_else(|e| panic!("{id}: {e}"));
        w.run_steps(2);
    }
    let ctx = w.ctx.clone();
    let seen = super::selection_inspect(w.state(), &ctx);
    let selected = seen.to_string();
    for id in &open {
        assert!(selected.contains(&format!("{{\"thread\":{id}}}")), "the selection in {id} was lost: {selected}");
    }
    // And the pane's own message is still selectable.
    w.state_mut().execute("ui.selectAllInMessage", json!({"pane": true})).unwrap();
}

#[test]
fn a_reply_that_becomes_a_forward_shows_what_it_carries() {
    use std::sync::Arc;
    let ctx = egui::Context::default();
    let body = mailcraft_model::Body {
        text: "Done.

-----Original Message-----
From: Ada
Sent: Monday
To: Ben
Subject: Plan

Old text
"
        .into(),
        html: None,
    };
    let reply = Arc::new(mailcraft_model::Message { id: 7, subject: "RE: Plan".into(), body: body.clone(), ..Default::default() });
    assert!(view::doc(&ctx, &reply, Place::Pane).history.is_some());
    // The same message, its subject changed by its server into a forward's: made again, not cut.
    let forward = Arc::new(mailcraft_model::Message { id: 7, subject: "FW: Plan".into(), body, ..Default::default() });
    assert!(view::doc(&ctx, &forward, Place::Pane).history.is_none());
}

#[test]
fn showing_the_quoted_text_lets_go_of_what_was_selected() {
    let (mut w, _, _, reply) = release_checklist();
    click(&mut w, "conversationRow", reply);
    w.state_mut().execute("ui.selectAllInMessage", json!({"thread": reply})).unwrap();
    w.run_steps(2);
    let selected = |w: &testing::Window| super::selection_inspect(w.state(), &w.ctx).to_string().contains(&format!("{{\"thread\":{reply}}}"));
    assert!(selected(&w));
    // What is shown changes: nothing hidden when it was selected may be copied.
    click(&mut w, "conversationQuoted", reply);
    w.run_steps(3);
    assert!(!selected(&w), "the selection outlived the quoted text being shown");
}

#[test]
fn page_down_after_a_click_in_a_stacked_message_scrolls_the_column() {
    let (mut w, ids) = long_conversation(60, None);
    w.state_mut().execute("mail.select", json!({"id": *ids.last().unwrap()})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    // The keys are for a stacked message once its text is selected (as a click in it does).
    let card = ids.iter().copied().rev().find(|id| drawn(&w, "conversationCard", *id)).unwrap();
    w.state_mut().execute("ui.selectAllInMessage", json!({"thread": card})).unwrap();
    w.run_steps(2);
    let top = |w: &testing::Window| w.state().hit.rect("conversationCard", card).map(|r| r.min.y);
    let before = top(&w);
    testing::key(&mut w, egui::Key::PageUp);
    w.run_steps(3);
    assert_ne!(top(&w), before, "Page Up didn't scroll the column");
}

#[test]
fn the_arrow_that_opens_a_long_to_line_does_not_close_its_stacked_message() {
    // The arrow (#2734) lies in the header of a stacked message, a click on which closes it.
    let (mut w, ids) = long_conversation(3, None);
    let (stacked, newest) = (ids[1], ids[2]);
    let many = (1..=60).map(|i| mailcraft_model::Address { name: format!("Reader {i}"), email: format!("r{i}@example.org") }).collect();
    std::sync::Arc::make_mut(w.state_mut().session.mailbox.messages.get_mut(&stacked).unwrap()).to = many;
    w.state_mut().execute("mail.select", json!({"id": newest})).unwrap();
    w.run_steps(FRAMES_TO_OPEN);
    let open = |w: &mut testing::Window| w.state_mut().text_selection.state(Place::Thread(stacked)).is_some_and(|s| s.recipients_open[0]);
    assert!(!open(&mut w));
    click(&mut w, "toToggle", stacked);
    assert!(open(&mut w), "the arrow didn't open the line");
    assert!(drawn(&w, "conversationCard", stacked), "the arrow closed the message");
    click(&mut w, "toToggle", stacked);
    assert!(!open(&mut w), "the arrow didn't fold the line");
    // The line of who sent it closes it, as before.
    click(&mut w, "conversationHeader", stacked);
    assert!(drawn(&w, "conversationRow", stacked));
}
