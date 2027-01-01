// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A `winmail.dat` that is all opened: no file in the list or in a forward, and one that came
//! before its formatted text was read is opened as its message is shown.

use mailcraft_model::{Attachment, FolderKind, Id, Mailbox, Message};
use mailcraft_tnef::test_writer::{Prop, Writer};
use serde_json::json;

use crate::{ReadIn, Session};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade up";

fn stream(html: bool) -> Vec<u8> {
    let mut w = Writer::new();
    if html {
        w.message_props(&[Prop::Binary(0x1013, b"<p>Hello <b>Ada</b></p><img src=\"cid:logo@01DA\" width=90 height=40>".to_vec())]);
    }
    w.attachment(
        1,
        &[
            Prop::Unicode(0x3707, "logo.png".into()),
            Prop::Unicode(0x370E, "image/png".into()),
            Prop::Unicode(0x3712, "logo@01DA".into()),
            Prop::Binary(0x3701, PNG.to_vec()),
        ],
    )
    .file("figures.csv", "text/csv", b"1,2")
    .finish()
}

fn file(name: &str, mime: &str, data: &[u8]) -> Attachment {
    Attachment::new(name, mime, data.to_vec())
}

/// A mailbox with one message as an older version read it in: the stream's files taken out, and
/// the stream beside them.
fn stored(files: Vec<Attachment>) -> (Session, Id) {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    let folder = mb.folder_of_kind(mb.accounts[0].id, FolderKind::Inbox).unwrap();
    let mut m = Message { folder, subject: "Figures".into(), attachments: files, ..Default::default() };
    m.body.text = "Hello Ada [cid:logo@01DA]".into();
    let id = mb.add_message(m).unwrap();
    (Session::new(mb), id)
}

fn as_it_came() -> Vec<Attachment> {
    vec![file("logo.png", "image/png", PNG), file("figures.csv", "text/csv", b"1,2"), file("winmail.dat", "application/ms-tnef", &stream(true))]
}

fn show(s: &mut Session, id: Id) {
    s.read_at(id, ReadIn::Pane, mailcraft_html::Env::for_pane(600.0, false), false);
}

fn listed(s: &Session, id: Id) -> Vec<String> {
    s.mailbox.message(id).unwrap().listed_attachments().map(|(_, a)| a.name.clone()).collect()
}

#[test]
fn a_stored_message_shows_what_its_winmail_dat_holds_once_it_is_opened() {
    let (mut s, id) = stored(as_it_came());
    show(&mut s, id);
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.html.as_deref().unwrap().contains("<b>Ada</b>"));
    assert_eq!(m.body.text, "Hello Ada [cid:logo@01DA]");
    assert_eq!(m.attachments.len(), 3, "nothing is thrown away");
    assert_eq!(listed(&s, id), ["figures.csv"]);
    // Forwarded, the files go, and the picture with the text; the stream stays behind.
    s.run("mail.forward", &json!({"id": id})).unwrap();
    let c = s.compose.as_ref().unwrap();
    assert_eq!(c.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["figures.csv"]);
    assert!(c.quote.as_ref().unwrap().html.contains("Ada"));
}

#[test]
fn a_file_the_owner_removed_is_not_put_back_and_the_stream_stays_listed() {
    let mut files = as_it_came();
    files.remove(1);
    let (mut s, id) = stored(files);
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_some());
    assert_eq!(listed(&s, id), ["winmail.dat"]);
}

#[test]
fn a_picture_is_drawn_and_not_a_stream_with_its_content_id_that_stays_listed() {
    let mut files = as_it_came();
    files.remove(1);
    files.rotate_right(1);
    files[0].content_id = "logo@01DA".into();
    // (Also when its sender called it what an opened one is called here.)
    let mut called = files.clone();
    (called[0].inline, called[0].mime) = (true, mailcraft_mime::tnef::OPENED.into());
    for files in [files, called] {
        let (mut s, id) = stored(files);
        show(&mut s, id);
        let m = s.mailbox.message(id).unwrap();
        let found = mailcraft_model::shown::PartIndex::new(&m.attachments).find("cid:logo@01DA").map(|(_, a)| a.name.as_str());
        assert_eq!(found, Some("logo.png"));
        assert_eq!(listed(&s, id), ["winmail.dat"]);
    }
}

#[test]
fn a_stream_with_no_formatted_text_or_in_a_draft_is_let_be() {
    let (mut s, id) = stored(vec![file("winmail.dat", "application/ms-tnef", &stream(false))]);
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_none());
    assert_eq!(listed(&s, id), ["winmail.dat"]);
    let (mut s, id) = stored(as_it_came());
    s.mailbox.message_mut(id).unwrap().draft = true;
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_none());
}

#[test]
fn a_message_with_nothing_but_an_opened_stream_has_no_files() {
    let mut opened = file("winmail.dat", "application/ms-tnef", &stream(true));
    (opened.inline, opened.mime) = (true, mailcraft_mime::tnef::OPENED.into());
    let (s, id) = stored(vec![opened]);
    let m = s.mailbox.message(id).unwrap();
    assert!(!m.has_attachments() && !crate::columns::sorts_with_files(m));
}

#[test]
fn a_stored_stream_its_sender_called_inline_is_listed_until_it_is_opened() {
    let mut files = as_it_came();
    files[2].inline = true;
    let (mut s, id) = stored(files);
    assert_eq!(listed(&s, id), ["logo.png", "figures.csv", "winmail.dat"]);
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_some());
    assert_eq!(listed(&s, id), ["figures.csv"]);
}

#[test]
fn a_stored_picture_with_the_content_id_of_its_stream_is_found() {
    let mut files = as_it_came();
    files[2].content_id = "logo@01DA".into();
    let (mut s, id) = stored(files);
    show(&mut s, id);
    assert_eq!(s.mailbox.message(id).unwrap().attachments[0].content_id, "logo@01DA");
    assert_eq!(listed(&s, id), ["figures.csv"]);
}

#[test]
fn a_message_too_large_to_open_is_opened_once_a_file_is_removed() {
    let mut files = as_it_came();
    files.push(file("film.mp4", "video/mp4", &vec![0; 17 * 1024 * 1024]));
    let (mut s, id) = stored(files);
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_none());
    s.mailbox.message_mut(id).unwrap().attachments.pop();
    show(&mut s, id);
    assert!(s.mailbox.message(id).unwrap().body.html.is_some());
}

/// The owner's own words are never given up for a file they attached: not in mail that waits to be
/// sent, nor in what was.
#[test]
fn a_winmail_dat_in_mail_going_out_stays_a_file() {
    for kind in [FolderKind::Outbox, FolderKind::Sent] {
        let (mut s, id) = stored(as_it_came());
        let folder = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, kind).unwrap();
        s.mailbox.message_mut(id).unwrap().folder = folder;
        s.dirty = false;
        show(&mut s, id);
        let m = s.mailbox.message(id).unwrap();
        assert!(m.body.html.is_none() && m.body.text == "Hello Ada [cid:logo@01DA]", "{kind:?}");
        assert!(listed(&s, id).contains(&"winmail.dat".to_string()) && !s.dirty, "{kind:?}");
    }
}

/// What opening a stored message brings into memory counts against the budget of such content.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn what_an_opened_stream_brings_into_memory_is_counted() {
    let (mut s, id) = stored(as_it_came());
    let before = s.resident_bytes();
    show(&mut s, id);
    assert!(s.resident_bytes() > before, "at least its HTML is new");
}
