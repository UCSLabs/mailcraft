// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server said of how large a message it takes: taken in, kept through Undo and forgotten
//! with the server it was said by; and the files of a message being written measured by it, against
//! what the message really is when it is sent. Invented people; no server is asked anything.

use mailcraft_model::send_limit::{GRAPH_MESSAGE_LIMIT, SendLimit};
use mailcraft_model::sync::{GraphMailResult, JmapMailResult, SyncResult};
use mailcraft_model::{Attachment, Directory, Id, OAuth, OAuthProvider};
use serde_json::json;

use super::send_limit::{FileSizes, Over, OverLimit, note, over_limit};
use crate::Session;

const KB: usize = 1024;
const MB: usize = 1024 * KB;

fn add(s: &mut Session, name: &str) -> Id {
    let host = |kind: &str| format!("{kind}.{name}.example");
    s.run(
        "account.add",
        &json!({"email": format!("ada@{name}.example"), "displayName": "Ada", "incoming": {"host": host("imap")}, "outgoing": {"host": host("smtp"), "port": 587}}),
    )
    .unwrap()["id"]
        .as_u64()
        .unwrap()
}

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let id = add(&mut s, "lumen");
    (s, id)
}

fn word(s: &Session, id: Id, most: usize) -> SendLimit {
    SendLimit::said(s.mailbox.account(id).unwrap(), Some(most as u64), None, 100).unwrap()
}

fn says(s: &mut Session, id: Id, most: usize) {
    let said = word(s, id, most);
    note(s, id, said);
}

fn known(s: &Session, id: Id) -> Option<u64> {
    s.mailbox.send_limits(id).message
}

fn write(s: &mut Session, account: Id, files: &[usize]) {
    s.run("mail.new", &json!({"account": account, "to": "maya@lumen.example", "subject": "The plans", "body": "Here they are."})).unwrap();
    for (n, size) in files.iter().enumerate() {
        attach(s, Attachment::new(format!("plan {n}.pdf"), "application/pdf", vec![b'x'; *size]));
    }
}

fn attach(s: &mut Session, file: Attachment) {
    s.compose.as_mut().unwrap().attachments.push(file);
}

fn over(s: &Session) -> OverLimit {
    over_limit(s, s.compose.as_ref().unwrap(), &mut FileSizes::default())
}

fn marked(s: &Session) -> (Vec<bool>, bool) {
    let over = over(s);
    (over.files.iter().map(Option::is_some).collect(), over.together.is_some())
}

/// How large the message being written is found to be.
fn measured(s: &mut Session, id: Id) -> u64 {
    let before = s.mailbox.account(id).unwrap().send_limit.clone();
    // (By the least limit there is, which its files are over.)
    says(s, id, 64 * KB);
    let c = s.compose.as_ref().unwrap();
    assert!(c.attachments.iter().all(|a| a.size() < 40 * KB), "none marked by itself");
    let size = over(s).together.unwrap().size;
    s.mailbox.account_mut(id).unwrap().send_limit = before;
    size
}

/// How large it is as it is sent.
fn really(s: &mut Session, id: Id) -> u64 {
    let sent = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    let m = super::account::sync_request(s, id).unwrap().outbox.into_iter().find(|m| m.id == sent).unwrap();
    let options = mailcraft_mime::WriteOptions { include_bcc: false, offset_minutes: 0 };
    mailcraft_mime_model::write_to_send(&m, &options).len() as u64
}

#[test]
fn the_size_is_what_the_message_is_when_it_is_sent() {
    let eml: String = "From: Kit <kit@example.net>\r\nSubject: Rota\r\n\r\n".to_string() + &"A line of it.\r\n".repeat(2 * KB);
    let files = |list: Vec<(&str, &str, Vec<u8>)>| list.into_iter().map(|(n, m, d)| Attachment::new(n, m, d)).collect::<Vec<_>>();
    let cases = [
        files(vec![("a.pdf", "application/pdf", vec![7; 30 * KB]), ("b.bin", "application/octet-stream", vec![0; 30 * KB + 1])]),
        files(vec![("Pl\u{e4}ne f\u{fc}r M\u{e4}rz.pdf", "application/pdf", vec![9; 30 * KB + 2]), ("", "", vec![1; 30 * KB])]),
        // An attached message goes as it is when it is clean text, else in base64.
        files(vec![("rota.eml", "message/rfc822", eml.clone().into_bytes()), ("x.pdf", "application/pdf", vec![1; 39 * KB])]),
        files(vec![("rota.eml", "message/rfc822", eml.replace("line", "l\u{ef}ne").into_bytes()), ("x.pdf", "application/pdf", vec![1; 30 * KB])]),
        files(vec![("empty.txt", "text/plain", Vec::new()), ("y.pdf", "application/pdf", vec![1; 39 * KB]), ("z", "", vec![1; 20 * KB])]),
    ];
    for (n, files) in cases.into_iter().enumerate() {
        for format in ["compose.formatHtml", "compose.formatPlain"] {
            let (mut s, id) = session();
            write(&mut s, id, &[]);
            s.run(format, &json!({})).unwrap();
            let text = "Gr\u{fc}\u{df}e, and a long line of it = ".repeat(60);
            s.run("compose.set", &json!({"body": text, "cc": "kit@example.net", "bcc": "bea@example.net"})).unwrap();
            for file in files.clone() {
                attach(&mut s, file);
            }
            let (found, sent) = (measured(&mut s, id), really(&mut s, id));
            // (More by the longest Message-ID there is; less by 2 for "7bit" where an attached
            // message goes in "base64", as it is written without its bytes.)
            assert!((sent - 2..=sent + 2).contains(&found), "{n} {format}: {found} for {sent}");
        }
    }
}

#[test]
fn exactly_the_limit_is_taken_and_one_more_is_not() {
    let (mut s, id) = session();
    write(&mut s, id, &[39 * KB, 39 * KB]);
    let size = measured(&mut s, id) as usize;
    says(&mut s, id, size);
    assert_eq!(marked(&s), (vec![false, false], false));
    says(&mut s, id, size - 1);
    let found = over(&s);
    assert_eq!(found, OverLimit { files: vec![None, None], together: Some(Over { size: size as u64, limit: size as u64 - 1, raw: false }) });
    // The same of one file.
    let (mut s, id) = session();
    write(&mut s, id, &[90 * KB]);
    let file = mailcraft_mime::base64_size(90 * KB as u64);
    says(&mut s, id, file as usize);
    assert_eq!(over(&s).files, [None]);
    says(&mut s, id, file as usize - 1);
    assert_eq!(over(&s).files, [Some(Over { size: file, limit: file - 1, raw: false })]);
}

/// A file too large by itself is marked alone; the box round them all shows when the others are
/// too large together as well.
#[test]
fn one_over_several_together_over_and_both() {
    let (mut s, id) = session();
    says(&mut s, id, 10 * MB);
    for (files, each, together) in [
        (vec![2 * MB, 3 * MB], vec![false, false], false),
        (vec![8 * MB, MB], vec![true, false], false),
        (vec![4 * MB, 4 * MB], vec![false, false], true),
        (vec![8 * MB, 4 * MB, 4 * MB], vec![true, false, false], true),
        (vec![8 * MB, 9 * MB], vec![true, true], false),
    ] {
        write(&mut s, id, &files);
        assert_eq!(marked(&s), (each, together), "{files:?}");
    }
    // A file is measured as it is sent: 8 MB of it is over 10 MB.
    let file = over(&s).files.first().copied().flatten().unwrap();
    assert!(file.size > 10 * MB as u64 && file.limit == 10 * MB as u64, "{file:?}");
    // Removing files mends it at once.
    s.compose.as_mut().unwrap().attachments.clear();
    assert_eq!(marked(&s), (vec![], false));
}

#[test]
fn the_limit_is_the_account_it_goes_froms_and_an_unknown_one_marks_nothing() {
    let (mut s, lumen) = session();
    let corvid = add(&mut s, "corvid");
    write(&mut s, lumen, &[8 * MB]);
    assert_eq!(marked(&s), (vec![false], false), "nothing known of either");
    says(&mut s, lumen, 10 * MB);
    assert_eq!(marked(&s), (vec![true], false));
    s.run("compose.set", &json!({"account": corvid})).unwrap();
    assert_eq!(s.compose.as_ref().unwrap().account, corvid);
    assert_eq!(marked(&s), (vec![false], false), "nothing known of this one");
    says(&mut s, corvid, 5 * MB);
    assert_eq!(over(&s).files.first().copied().flatten().unwrap().limit, 5 * MB as u64);
}

/// The files' own limit of a JMAP server is of the files as they are, not as they are encoded.
#[test]
fn a_limit_of_the_files_is_measured_before_they_are_encoded() {
    let (mut s, id) = session();
    let a = s.mailbox.account(id).unwrap();
    let said = SendLimit::said(a, Some(100 * MB as u64), Some(5 * MB as u64), 100).unwrap();
    note(&mut s, id, said);
    write(&mut s, id, &[5 * MB]);
    assert_eq!(marked(&s), (vec![false], false), "more than 5 MB encoded, and exactly 5 MB as it is");
    write(&mut s, id, &[3 * MB, 3 * MB]);
    assert_eq!(over(&s).together, Some(Over { size: 6 * MB as u64, limit: 5 * MB as u64, raw: true }));
    write(&mut s, id, &[5 * MB + 1]);
    assert_eq!(over(&s).files, [Some(Over { size: 5 * MB as u64 + 1, limit: 5 * MB as u64, raw: true })]);
}

#[test]
fn a_run_teaches_the_limit_and_it_is_no_step_of_undo() {
    let (mut s, id) = session();
    s.dirty = false;
    s.history.clear();
    let result = |said: SendLimit| SyncResult { account: id, email: "ada@lumen.example".into(), send_limit: Some(said), ..Default::default() };
    let said = word(&s, id, 10 * MB);
    super::account::apply_sync(&mut s, result(said.clone())).unwrap();
    assert_eq!(known(&s, id), Some(10 * MB as u64));
    assert!(s.dirty && s.undo_label().is_none(), "to be saved, and no step");
    // The same word later is no change: the mailbox isn't saved for it.
    s.dirty = false;
    super::account::apply_sync(&mut s, result(SendLimit { said_at: 900, ..said })).unwrap();
    assert!(!s.dirty);
}

#[test]
fn a_jmap_run_and_a_personal_microsoft_accounts_teach_it_too() {
    let mut s = Session::empty();
    let session = "https://jmap.lumen.example/session";
    let jmap =
        s.run("account.add", &json!({"email": "ada@lumen.example", "kind": "jmap", "jmap": {"session": session}})).unwrap()["id"].as_u64().unwrap();
    let said = word(&s, jmap, 25 * MB);
    let result =
        JmapMailResult { account: jmap, email: "ada@lumen.example".into(), session: session.into(), send_limit: Some(said), ..Default::default() };
    super::jmap_mail::apply_jmap_mail(&mut s, result).unwrap();
    assert_eq!(known(&s, jmap), Some(25 * MB as u64));

    let add = |s: &mut Session, email: &str, directory: Directory| {
        let id = s.run("account.add", &json!({"email": email, "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
        s.mailbox.account_mut(id).unwrap().oauth = Some(OAuth { provider: OAuthProvider::Microsoft, directory, ..Default::default() });
        id
    };
    let personal = add(&mut s, "ada@outlook.example", Directory::Personal);
    assert_eq!(known(&s, personal), None);
    let said = word(&s, personal, 35 * MB);
    let result = GraphMailResult { account: personal, email: "ada@outlook.example".into(), send_limit: Some(said), ..Default::default() };
    super::graph_mail::apply_graph_mail(&mut s, result).unwrap();
    assert_eq!(known(&s, personal), Some(35 * MB as u64));
    // One at work goes through Graph, which takes what MailCraft sends it.
    let work = add(&mut s, "ada@corvid.example", Directory::Organisation);
    assert_eq!(known(&s, work), Some(GRAPH_MESSAGE_LIMIT));
}

#[test]
fn another_server_for_the_account_forgets_it_and_other_changes_do_not() {
    let (mut s, id) = session();
    says(&mut s, id, 10 * MB);
    s.run("account.edit", &json!({"id": id, "displayName": "Ada L"})).unwrap();
    assert_eq!(known(&s, id), Some(10 * MB as u64));
    let late = word(&s, id, 10 * MB);
    s.run("account.edit", &json!({"id": id, "outgoing": {"host": "smtp.corvid.example", "port": 587}})).unwrap();
    assert_eq!((known(&s, id), s.mailbox.account(id).unwrap().send_limit.clone()), (None, None));
    // An answer of the server before that came late is not this one's.
    assert!(!note(&mut s, id, late));
    assert_eq!(known(&s, id), None);
}

#[test]
fn undo_neither_brings_back_nor_loses_what_the_server_said() {
    // Learnt after a step: undoing the step leaves it, and so does the redo.
    let (mut s, id) = session();
    s.run("account.edit", &json!({"id": id, "displayName": "Ada L"})).unwrap();
    says(&mut s, id, 10 * MB);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!((s.mailbox.account(id).unwrap().display_name.as_str(), known(&s, id)), ("Ada", Some(10 * MB as u64)));
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(known(&s, id), Some(10 * MB as u64));
    // A word taken back since doesn't return with an undo.
    s.run("account.edit", &json!({"id": id, "displayName": "Ada Q"})).unwrap();
    let none = SendLimit::said(s.mailbox.account(id).unwrap(), None, None, 200).unwrap();
    assert!(note(&mut s, id, none));
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(known(&s, id), None);
    // Another server and back: each has its own.
    says(&mut s, id, 10 * MB);
    s.run("account.edit", &json!({"id": id, "outgoing": {"host": "smtp.corvid.example", "port": 587}})).unwrap();
    says(&mut s, id, 20 * MB);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(known(&s, id), Some(10 * MB as u64));
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(known(&s, id), Some(20 * MB as u64));
}

/// An attached message a server on the way might change goes in base64 in a signed message, and
/// turning Sign on or off is seen, whatever was found before.
#[test]
fn an_attached_message_is_measured_as_the_signed_message_carries_it() {
    let (mut s, id) = session();
    says(&mut s, id, 100 * KB);
    write(&mut s, id, &[]);
    let eml = "From: Kit <kit@example.net>\r\nSubject: Rota\r\n\r\n".to_string() + &"From here on, a line. \r\n".repeat(90 * KB / 24);
    attach(&mut s, Attachment::new("rota.eml", "message/rfc822", eml.into_bytes()));
    let mut sizes = FileSizes::default();
    for (sign, over) in [(false, false), (true, true), (false, false)] {
        s.compose.as_mut().unwrap().sign = Some(sign);
        let found = over_limit(&s, s.compose.as_ref().unwrap(), &mut sizes);
        assert_eq!(found.files[0].is_some(), over, "signed: {sign}");
    }
}

/// The text is measured in the form it is signed in too, beside a small file.
#[test]
fn the_text_is_measured_as_it_is_signed() {
    let (mut s, id) = session();
    says(&mut s, id, 150 * KB);
    write(&mut s, id, &[KB]);
    s.run("compose.formatPlain", &json!({})).unwrap();
    s.run("compose.set", &json!({"body": "From here.\n".repeat(12000)})).unwrap();
    for (sign, over) in [(false, false), (true, true)] {
        s.compose.as_mut().unwrap().sign = Some(sign);
        assert_eq!(marked(&s), (vec![false], over), "signed: {sign}");
    }
    // To the few octets of the content's own fields.
    let c = s.compose.as_ref().unwrap();
    let message = super::compose::to_measure(&s, c).unwrap();
    let signed = mailcraft_mime_model::signable(&message).len() as u64;
    let found = over(&s).together.unwrap().size;
    assert!(found > signed && found - signed < KB as u64, "{found} for {signed} and the fields");
}

/// Encrypt takes the message in the form a signature does, signed or not.
#[test]
fn an_attached_message_is_measured_as_the_encrypted_message_carries_it() {
    let (mut s, id) = session();
    s.clock.now = Some(1_900_000_000);
    let maya = include_bytes!("../../../smime/testdata/maya.enc.der");
    s.run("keys.import", &json!({"data": mailcraft_charset::base64::STANDARD.encode(maya)})).unwrap();
    says(&mut s, id, 150 * KB);
    write(&mut s, id, &[]);
    let eml = "Subject: Rota\r\n\r\n".to_string() + &"From here on, a line. \r\n".repeat(4000);
    attach(&mut s, Attachment::new("rota.eml", "message/rfc822", eml.into_bytes()));
    assert_eq!(marked(&s), (vec![false], false), "in the clear");
    let c = s.compose.as_mut().unwrap();
    (c.sign, c.encrypt) = (Some(false), Some(true));
    let over = over(&s).files[0].unwrap();
    assert!((175 * KB as u64..185 * KB as u64).contains(&over.size), "base64 twice: {over:?}");
}

#[test]
fn a_file_found_before_is_not_read_through_again_and_is_not_held() {
    let mut sizes = FileSizes::default();
    let (mut s, id) = session();
    says(&mut s, id, 64 * KB);
    write(&mut s, id, &[90 * KB]);
    let first = over_limit(&s, s.compose.as_ref().unwrap(), &mut sizes);
    assert_eq!(over_limit(&s, s.compose.as_ref().unwrap(), &mut sizes), first);
    let data = std::sync::Arc::downgrade(&s.compose.as_ref().unwrap().attachments[0].data);
    s.compose = None;
    assert_eq!(data.strong_count(), 0, "a closed message's file leaves memory");
}
