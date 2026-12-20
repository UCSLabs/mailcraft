// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The files inside an attached message, as its chip's menu shows them (#3026): names cut short
//! keep their kind, and the listing is read once for the attached message's bytes.
//!
//! The people and files are invented.

use mailcraft_engine::Session;
use mailcraft_model::{Attachment, ContentRef, Mailbox, Message};
use serde_json::json;

use super::*;
use crate::{MailApp, Services};

/// A message from Bo, as it is forwarded as an attachment, with `file` in it.
fn forwarded(file: &str) -> Vec<u8> {
    format!(
        "From: Bo Brandt <bo@example.org>\r\nSubject: The plans\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n--b\r\nContent-Type: text/plain; name=\"{file}\"\r\nContent-Disposition: attachment; filename=\"{file}\"\r\n\r\nThe plans.\r\n--b--\r\n"
    )
    .into_bytes()
}

/// A window on Ada's mailbox with one message, Bo's message attached to it.
fn app() -> (MailApp, Id) {
    let mut mb = Mailbox::with_local_account("Ada", "ada@example.org");
    let inbox = mb.inbox().unwrap();
    let m = Message {
        folder: inbox,
        subject: "Fw: The plans".into(),
        attachments: vec![Attachment::new("The plans.eml", "message/rfc822", forwarded("plans.txt"))],
        ..Default::default()
    };
    let id = mb.add_message(m).unwrap();
    let mut app = MailApp::new(Session::new(mb), Services::default());
    app.autosave = false;
    (app, id)
}

fn names(files: &[AttachedFile]) -> Vec<&str> {
    files.iter().map(|f| f.name.as_str()).collect()
}

/// Review of #3078: a long name used to lose its end, and with it the kind of file it is
/// (`….pdf…` for a web page named like a PDF).
#[test]
fn a_long_name_keeps_its_kind_when_it_is_cut_short() {
    let file = |name: &str| AttachedFile { inner: 0, name: name.into(), mime: "text/html".into(), size: 1 };
    let long = shown(&file("Fattura n. 2026-000123 del 15-12-2026 Studio Rossi copia conforme.pdf.html"));
    assert!(long.ends_with("….html"), "{long}");
    assert_eq!(long.chars().count(), MAX_SHOWN);
    assert_eq!(shown(&file("plans.pdf")), "plans.pdf");
    // Shown as it is saved: a right-to-left override doesn't turn it round.
    assert!(!shown(&file("invoice\u{202e}fdp.exe")).contains('\u{202e}'));
}

/// Review of #3078: the listing was read again each time the mailbox changed while the menu was
/// open, which a Send/Receive does many times. It is read again only when the bytes change, and
/// one that couldn't be read is tried again once the mailbox does.
#[test]
fn the_listing_is_read_once_for_the_attached_messages_bytes() {
    let (mut app, id) = app();
    assert_eq!(names(&listing(&mut app, id, 0).unwrap()), ["plans.txt"]);
    let read_at = app.attached_files.as_ref().map(|(_, rev, _)| *rev);
    app.session.run("mail.flag", &json!({"id": id})).unwrap();
    assert_ne!(Some(app.session.rev()), read_at);
    assert_eq!(names(&listing(&mut app, id, 0).unwrap()), ["plans.txt"]);
    assert_eq!(app.attached_files.as_ref().map(|(_, rev, _)| *rev), read_at, "not read again");
    // Other bytes: read again.
    app.session.mailbox.message_mut(id).unwrap().attachments[0] = Attachment::new("The plans.eml", "message/rfc822", forwarded("drawings.txt"));
    assert_eq!(names(&listing(&mut app, id, 0).unwrap()), ["drawings.txt"]);
    // Bytes that aren't here: tried again once the mailbox changes, not every frame.
    let gone = ContentRef { sha256: [7; 32], len: 10 };
    let a = &mut app.session.mailbox.message_mut(id).unwrap().attachments[0];
    (a.data, a.kept) = (Default::default(), Some(gone));
    assert!(listing(&mut app, id, 0).is_err());
    let failed_at = app.attached_files.as_ref().map(|(_, rev, _)| *rev);
    assert!(listing(&mut app, id, 0).is_err());
    assert_eq!(app.attached_files.as_ref().map(|(_, rev, _)| *rev), failed_at);
    app.session.run("mail.flag", &json!({"id": id})).unwrap();
    assert!(listing(&mut app, id, 0).is_err());
    assert_eq!(app.attached_files.as_ref().map(|(_, rev, _)| *rev), Some(app.session.rev()), "tried again");
}
