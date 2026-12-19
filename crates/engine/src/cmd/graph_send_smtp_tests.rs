// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A personal Microsoft account kept in step through Graph sends over SMTP (#2603): the run is
//! told so, and every message goes as its own MIME (a reply threading by what it answers), the
//! draft the server has of it to be taken away once it has gone. A work account's go as before.
//! What went is kept in Sent Items, as an Exchange server account's is, until Outlook.com's copy
//! comes down and is taken for it (#2952).

use mailcraft_model::sync::{
    DraftOf, GraphMailResult, GraphMessage, MessageChange, MessagePage, SMTP_SENDING_OFF, SendDone, SendOutcome, ServerDraft, ServerMessage,
};
use mailcraft_model::{Address, Directory, FolderKind, Id, Message, OAuth, OAuthProvider, ServerFolder};
use serde_json::json;

use crate::Session;

fn session(directory: Directory) -> (Session, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    s.mailbox.account_mut(account).unwrap().oauth = Some(OAuth { provider: OAuthProvider::Microsoft, directory, ..Default::default() });
    (s, account)
}

/// A reply to Kit waiting in the Outbox; with `server_draft`, one the server has a draft of
/// (made with `createReply`).
fn queue_reply(s: &mut Session, account: Id, server_draft: bool) -> Id {
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    let mut m = Message {
        folder: outbox,
        from: Address::new("Ada", "ada@example.org"),
        to: vec![Address::new("Kit", "kit@example.net")],
        bcc: vec![Address::new("Bea", "bea@example.net")],
        subject: "RE: Rota".into(),
        date: 1_790_000_000,
        message_id: "reply.1@example.org".into(),
        in_reply_to: "rota.1@example.net".into(),
        references: vec!["start@example.net".into(), "rota.1@example.net".into()],
        ..Default::default()
    };
    if server_draft {
        m.server = Some(ServerMessage { id: "AAMk-draft-1".into(), ..Default::default() });
        m.server_draft =
            Some(ServerDraft { marker: "mailcraft-draft-t-1-1".into(), of: Some(DraftOf::default()), pending: true, ..Default::default() });
    }
    s.mailbox.add_message(m).unwrap()
}

#[test]
fn a_personal_accounts_outbox_goes_as_mime_and_its_server_draft_is_named_to_go_after() {
    let (mut s, account) = session(Directory::Personal);
    let reply = queue_reply(&mut s, account, true);
    let fresh = queue_reply(&mut s, account, false);
    let request = super::graph_mail::graph_mail_request(&s, account).unwrap();
    assert!(request.send_by_smtp);
    let up = |id: Id| request.sends.iter().find(|up| up.message == id).cloned().unwrap();
    // Saved as a draft on the server: its own bytes, never the server's draft sent; the draft goes after.
    let saved = up(reply);
    assert!(saved.draft.is_none() && saved.mime.is_some(), "{saved:?}");
    assert_eq!(saved.discard, "AAMk-draft-1");
    // Never saved: its own bytes, nothing to take away.
    let never = up(fresh);
    assert!(never.draft.is_none() && never.mime.is_some() && never.discard.is_empty(), "{never:?}");
    // A reply threads: what goes says what it answers, and never who was Bcc'd.
    let m = saved.mime.unwrap();
    let options = mailcraft_mime_model::WriteOptions { include_bcc: false, ..Default::default() };
    let wire = String::from_utf8_lossy(&mailcraft_mime_model::write_to_send(&m, &options)).to_string();
    let header = wire.split("\r\n\r\n").next().unwrap_or_default();
    assert!(header.contains("In-Reply-To: <rota.1@example.net>"), "{header}");
    assert!(header.contains("References: <start@example.net> <rota.1@example.net>"), "{header}");
    assert!(!header.to_ascii_lowercase().contains("bcc") && !wire.contains("bea@example.net"), "{header}");
}

#[test]
fn a_work_accounts_outbox_goes_as_before() {
    let (mut s, account) = session(Directory::Organisation);
    let reply = queue_reply(&mut s, account, true);
    let request = super::graph_mail::graph_mail_request(&s, account).unwrap();
    assert!(!request.send_by_smtp);
    let up = request.sends.iter().find(|up| up.message == reply).cloned().unwrap();
    // Sent as the server's draft, brought up to date first.
    assert!(up.draft.is_some() && up.mime.is_none() && up.discard.is_empty(), "{up:?}");
    // And the request says nothing of SMTP.
    let answered = serde_json::to_value(&request).unwrap();
    assert!(answered.get("sendBySmtp").is_none(), "{answered}");
}

#[test]
fn only_a_personal_microsoft_account_kept_in_step_through_graph_sends_over_smtp() {
    let (s, account) = session(Directory::Personal);
    let a = s.mailbox.account(account).unwrap().clone();
    assert!(super::graph_send::sends_by_smtp(&a));
    // Its shared mailbox, were it to have one; an IMAP account; a Google sign-in: never.
    assert!(!super::graph_send::sends_by_smtp(&mailcraft_model::Account { shared_of: Some(1), ..a.clone() }));
    assert!(!super::graph_send::sends_by_smtp(&mailcraft_model::Account { kind: mailcraft_model::AccountKind::Imap, ..a.clone() }));
    let google = OAuth { provider: OAuthProvider::Google, directory: Directory::Personal, ..Default::default() };
    assert!(!super::graph_send::sends_by_smtp(&mailcraft_model::Account { oauth: Some(google), ..a.clone() }));
    // An Outlook.com address whose directory isn't known yet is a personal account.
    let unknown = mailcraft_model::Account { email: "ada@outlook.com".into(), oauth: Some(OAuth::default()), ..a };
    assert!(super::graph_send::sends_by_smtp(&unknown));
}

/// A draft the server made whose id never came back (the answer to its make was lost) is named by
/// its marker, for the run to find and take away once the message has gone.
#[test]
fn a_server_draft_whose_id_never_came_back_is_named_by_its_marker() {
    let (mut s, account) = session(Directory::Personal);
    let id = queue_reply(&mut s, account, true);
    s.mailbox.message_mut(id).unwrap().server = None;
    let request = super::graph_mail::graph_mail_request(&s, account).unwrap();
    let up = request.sends.iter().find(|up| up.message == id).cloned().unwrap();
    assert!(up.draft.is_none() && up.mime.is_some() && up.discard.is_empty(), "{up:?}");
    assert_eq!(up.discard_marker, "mailcraft-draft-t-1-1");
}

#[test]
fn mail_microsoft_wont_take_over_smtp_is_held_saying_what_to_do_instead() {
    let (mut s, account) = session(Directory::Personal);
    let id = queue_reply(&mut s, account, false);
    let mut result = GraphMailResult { account, email: "ada@example.org".into(), ..Default::default() };
    result.sent = vec![SendDone {
        message: id,
        outcome: SendOutcome::Held { lost: false, why: SMTP_SENDING_OFF.into() },
        draft: None,
        draft_left: String::new(),
        blind_sent: Vec::new(),
        filed_as: String::new(),
    }];
    super::graph_mail::apply_graph_mail(&mut s, result).unwrap();
    let held = s.mailbox.message(id).unwrap().held.clone();
    assert!(held.contains("Microsoft has turned off") && held.contains("Outlook.com in a web browser"), "{held}");
    assert!(!held.contains("Change it"), "{held}");
    // Held, not tried again by itself; Send Again puts it back.
    assert!(super::graph_mail::graph_mail_request(&s, account).unwrap().sends.is_empty());
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    assert_eq!(super::graph_mail::graph_mail_request(&s, account).unwrap().sends.len(), 1);
}

/// A personal account whose Sent Items its server knows as `FS`.
fn personal() -> (Session, Id) {
    let (mut s, account) = session(Directory::Personal);
    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    s.mailbox.folder_mut(sent).unwrap().server = Some(ServerFolder { id: "FS".into(), ..Default::default() });
    (s, account)
}

/// A run asked for as a host asks for one (`sync.graphRequest`): the messages it sends.
fn asked(s: &mut Session, account: Id) -> Vec<Id> {
    let request = s.run("sync.graphRequest", &json!({"account": account})).unwrap();
    request["sends"].as_array().map(|sends| sends.iter().filter_map(|send| send["message"].as_u64()).collect()).unwrap_or_default()
}

/// The Message-ID Outlook.com's SMTP server gives what it takes, in place of the message's own
/// (#2952 review): its copy in Sent Items has it.
const FILED: &str = "AM0PR01MB1234ABCD@AM0PR01MB1234.eurprd01.prod.outlook.example";

/// The run's answer for `message`: `outcome`, and the server's draft of it the run couldn't take
/// away (`draft_left`, empty for none). One that went was given [`FILED`].
fn answered(s: &mut Session, account: Id, message: Id, outcome: SendOutcome, draft_left: &str) {
    let filed_as = if outcome == SendOutcome::Sent { FILED } else { "" };
    answered_as(s, account, message, outcome, draft_left, filed_as);
}

/// [`answered`], the server having said `filed_as` (empty for nothing).
fn answered_as(s: &mut Session, account: Id, message: Id, outcome: SendOutcome, draft_left: &str, filed_as: &str) {
    let done = SendDone { message, outcome, draft_left: draft_left.into(), filed_as: filed_as.into(), ..Default::default() };
    let result = GraphMailResult { account, email: "ada@example.org".into(), sent: vec![done], ..Default::default() };
    super::graph_mail::apply_graph_mail(s, result).unwrap();
}

/// A later run lists the copy Outlook.com filed in Sent Items: an id of its own, and (given) the
/// Message-ID its SMTP server wrote.
fn copy_listed(s: &mut Session, account: Id, message_id: &str) {
    let server = ServerMessage { id: "AAkS1".into(), folder: "FS".into(), change_key: "CK1".into(), read: Some(true), ..Default::default() };
    let copy = GraphMessage {
        server,
        message_id: message_id.into(),
        subject: "RE: Rota".into(),
        from: Address::new("Ada", "ada@example.org"),
        to: vec![Address::new("Kit", "kit@example.net")],
        draft: Some(false),
        ..Default::default()
    };
    let page = MessagePage { folder: "FS".into(), messages: vec![copy], ..Default::default() };
    let result = GraphMailResult { account, email: "ada@example.org".into(), pages: vec![page], ..Default::default() };
    super::graph_mail::apply_graph_mail(s, result).unwrap();
}

/// Whether the next run deletes the server's message `server`.
fn deletes(s: &Session, account: Id, server: &str) -> bool {
    let request = super::graph_mail::graph_mail_request(s, account).unwrap();
    request.messages.iter().any(|c| matches!(c, MessageChange::Delete { id } if id == server))
}

#[test]
fn a_message_sent_over_smtp_stays_in_sent_items_while_outlook_coms_copy_is_to_come() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    assert!(asked(&mut s, account).contains(&id));
    assert!(s.mailbox.message(id).unwrap().sent_clear, "recorded as going neither Signed nor Encrypted");
    answered(&mut s, account, id, SendOutcome::Sent, "");

    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let m = s.mailbox.message(id).expect("the message that went is not forgotten");
    assert_eq!((m.folder, m.account, m.read, m.draft), (sent, account, true, false), "in Sent Items, as what was sent");
    assert!(m.server.is_none() && m.server_draft.is_none() && m.held.is_empty() && !m.sending && m.sent_here);
    assert!(super::graph_mail::graph_mail_request(&s, account).unwrap().sends.is_empty(), "not sent again");
}

#[test]
fn outlook_coms_copy_is_taken_for_the_message_kept_not_added_beside_it() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    copy_listed(&mut s, account, FILED);

    let same: Vec<_> = s.mailbox.messages.values().filter(|m| m.message_id == FILED).collect();
    assert_eq!(same.len(), 1, "one message, not the kept one and Outlook.com's");
    assert_eq!(same[0].id, id, "the one kept here");
    assert_eq!(same[0].server.as_ref().map(|server| server.id.as_str()), Some("AAkS1"), "now the server's by its id");
    assert!(!same[0].draft);
}

#[test]
fn a_reply_made_on_the_server_is_kept_and_its_draft_still_goes() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, true);
    assert!(asked(&mut s, account).contains(&id));
    // The run couldn't take the server's draft away once the message had gone: it goes next run.
    answered(&mut s, account, id, SendOutcome::Sent, "AAMk-draft-1");

    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let m = s.mailbox.message(id).expect("kept");
    assert_eq!(m.folder, sent);
    assert!(!m.draft && m.server.is_none() && m.server_draft.is_none() && m.sent_here, "no longer the server's draft");
    assert!(deletes(&s, account, "AAMk-draft-1"), "the draft is still taken away");
}

#[test]
fn a_message_sent_signed_over_smtp_is_not_kept_here_in_the_clear() {
    use mailcraft_model::digital_signature::SignatureFormat;
    use mailcraft_model::signing::SigningKey;
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    s.mailbox.message_mut(id).unwrap().sign_with =
        Some(SigningKey { format: SignatureFormat::Smime, fingerprint: "AB".repeat(32), label: String::new() });
    assert!(asked(&mut s, account).contains(&id));
    assert!(!s.mailbox.message(id).unwrap().sent_clear);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    // Forgotten, as before: Outlook.com's copy (the signed one) comes down as the message sent.
    assert!(s.mailbox.message(id).is_none(), "the clear text is not kept");
}

#[test]
fn a_message_outlook_com_has_not_taken_waits_in_the_outbox() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Waits, "");
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().folder, outbox);
    assert!(asked(&mut s, account).contains(&id), "offered again");
}

#[test]
fn a_sent_message_deleted_for_good_before_its_copy_is_listed_does_not_come_back() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    s.mailbox.remove_message(id).unwrap();
    copy_listed(&mut s, account, FILED);
    assert!(!s.mailbox.messages.values().any(|m| m.message_id == FILED), "the copy doesn't come back");
    assert!(deletes(&s, account, "AAkS1"), "Outlook.com's copy is deleted there too");
}

#[test]
fn a_work_accounts_message_that_went_is_forgotten_as_before() {
    let (mut s, account) = session(Directory::Organisation);
    let id = queue_reply(&mut s, account, false);
    assert!(asked(&mut s, account).contains(&id));
    answered(&mut s, account, id, SendOutcome::Sent, "");
    assert!(s.mailbox.message(id).is_none(), "the server's copy comes down as the message sent");
}

#[test]
fn a_run_the_window_plans_records_how_its_messages_go_too() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    let planned = crate::sync_driver::plan_graph_mail(&mut s, account, false, "refresh".into());
    assert!(matches!(planned, Ok(crate::sync_driver::MailStart::Run(_))));
    assert!(s.mailbox.message(id).unwrap().sent_clear);
}

#[test]
fn a_host_asking_through_sync_request_records_how_its_messages_go_too() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    let request = s.run("sync.request", &json!({"account": account})).unwrap();
    assert_eq!(request["graph"], json!(true));
    assert!(s.mailbox.message(id).unwrap().sent_clear);
}

/// The local account's Inbox, the account made for it.
fn local_inbox(s: &mut Session) -> Id {
    let local = s.run("account.add", &json!({"email": "ada@example.net"})).unwrap()["id"].as_u64().unwrap();
    s.mailbox.folder_of_kind(local, FolderKind::Inbox).unwrap()
}

/// #2952 review: kept as sent, then moved to a folder on this computer before Outlook.com's copy
/// is listed: the copy is deleted there when it is, not brought down beside the message moved.
#[test]
fn a_sent_message_moved_to_another_account_before_its_copy_is_listed_does_not_come_back() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    let inbox = local_inbox(&mut s);
    s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    assert!(s.mailbox.message(id).is_some_and(|m| m.folder == inbox && !m.sent_clear));
    copy_listed(&mut s, account, FILED);
    let same: Vec<Id> = s.mailbox.messages.values().filter(|m| m.message_id == FILED).map(|m| m.id).collect();
    assert_eq!(same, [id], "only the message moved");
    assert!(deletes(&s, account, "AAkS1"), "Outlook.com's copy is deleted there");
}

/// The move undone before the copy is listed: a message moved out of a Microsoft account stays
/// where it was moved (an undo never makes another server's move), so its copy still goes.
#[test]
fn an_undone_move_to_another_account_leaves_the_message_there_and_its_copy_still_goes() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    let inbox = local_inbox(&mut s);
    s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    assert!(s.undo());
    assert!(s.mailbox.message(id).is_some_and(|m| m.folder == inbox && !m.sent_clear));
    assert_eq!(s.mailbox.sent_copies_unwanted.len(), 1);
    copy_listed(&mut s, account, FILED);
    let same: Vec<Id> = s.mailbox.messages.values().filter(|m| m.message_id == FILED).map(|m| m.id).collect();
    assert_eq!(same, [id]);
    assert!(deletes(&s, account, "AAkS1"));
}

/// #2952 review: a message with no Message-ID (one imported, sent from the Outbox) is kept under
/// the one Outlook.com gave it, which its copy has: taken for it, not added beside it.
#[test]
fn a_message_with_no_message_id_is_kept_under_the_one_outlook_com_gave_it() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    s.mailbox.message_mut(id).unwrap().message_id.clear();
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    assert_eq!(s.mailbox.message(id).unwrap().message_id, FILED);
    copy_listed(&mut s, account, FILED);
    let same: Vec<Id> = s.mailbox.messages.values().filter(|m| m.subject == "RE: Rota").map(|m| m.id).collect();
    assert_eq!(same, [id]);
}

/// #2952 review, seen on a real account: Outlook.com files its copy under the Message-ID its SMTP
/// server wrote, not this program's. The message kept takes that one, which its copy (and a reply
/// to it) carries, and the copy is taken for it, not added beside it.
#[test]
fn the_message_kept_takes_the_message_id_outlook_com_gave_it() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    assert_eq!(s.mailbox.message(id).unwrap().message_id, FILED);
    copy_listed(&mut s, account, FILED);
    let same: Vec<Id> = s.mailbox.messages.values().filter(|m| m.subject == "RE: Rota").map(|m| m.id).collect();
    assert_eq!(same, [id], "one message in Sent Items");
}

/// A server that names no Message-ID, or something that isn't plainly one: the message is
/// forgotten, as before, and Outlook.com's copy comes down as the message sent. Never two.
#[test]
fn a_message_outlook_com_named_no_id_for_is_forgotten_as_before() {
    for said in ["", "no-at-sign", "<AM0PR@x.example>", "a b@x.example", "a@b@x.example", &format!("{}@x.example", "a".repeat(1_000))] {
        let (mut s, account) = personal();
        let id = queue_reply(&mut s, account, false);
        asked(&mut s, account);
        answered_as(&mut s, account, id, SendOutcome::Sent, "", said);
        assert!(s.mailbox.message(id).is_none(), "{said:?}");
        copy_listed(&mut s, account, FILED);
        assert_eq!(s.mailbox.messages.values().filter(|m| m.subject == "RE: Rota").count(), 1, "{said:?}");
    }
}

/// CodeRabbit on #2964: moved into another account whose server is to be given it, which may
/// refuse it and send it back, the copy it leaves isn't deleted on its account's server.
#[test]
fn a_kept_message_moved_into_another_server_account_leaves_its_copy_alone() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    let other = s.run("account.add", &json!({"email": "bea@example.net", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let inbox = s.mailbox.folder_of_kind(other, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    assert!(s.mailbox.sent_copies_unwanted.is_empty());
    copy_listed(&mut s, account, FILED);
    assert!(!deletes(&s, account, "AAkS1"), "the copy on Outlook.com stays");
}

/// CodeRabbit on #2964: a folder deleted for good with a kept message in it, before its copy is
/// listed: the copy is deleted when it is, as for the message deleted on its own.
#[test]
fn a_folder_deleted_with_a_kept_message_in_it_does_not_bring_its_copy_back() {
    let (mut s, account) = personal();
    let id = queue_reply(&mut s, account, false);
    asked(&mut s, account);
    answered(&mut s, account, id, SendOutcome::Sent, "");
    let folder = s.mailbox.add_folder(account, None, "Kept").unwrap();
    s.mailbox.move_message(id, folder).unwrap();
    assert!(s.mailbox.message(id).is_some_and(|m| m.sent_clear), "moved in its account, still the one sent");
    // Into Deleted Items first, then for good from there.
    assert!(!s.mailbox.delete_folder(folder).unwrap());
    assert!(s.mailbox.message(id).is_some());
    assert!(s.mailbox.delete_folder(folder).unwrap());
    assert!(s.mailbox.message(id).is_none());
    copy_listed(&mut s, account, FILED);
    assert!(!s.mailbox.messages.values().any(|m| m.message_id == FILED), "the copy doesn't come back");
    assert!(deletes(&s, account, "AAkS1"));
}
