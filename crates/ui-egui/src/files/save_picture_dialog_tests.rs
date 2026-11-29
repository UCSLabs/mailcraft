// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Saving a picture without a message id keeps the message that was focused when the dialog
//! opened. Answering after another message is selected still writes that picture.

use std::sync::mpsc;

use mailcraft_engine::Session;
use mailcraft_model::{Attachment, Body, Mailbox, Message};
use serde_json::json;

use super::FileDialogRequest;
use crate::{MailApp, Services};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(4, 4, image::Rgba([rgb[0], rgb[1], rgb[2], 255])));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn part(name: &str, id: &str, bytes: Vec<u8>) -> Attachment {
    Attachment { content_id: id.to_string(), inline: true, ..Attachment::new(name, "application/octet-stream", bytes) }
}

fn message(folder: u64, html: &str, attachment: Attachment) -> Message {
    Message {
        folder,
        subject: "A picture".into(),
        body: Body { html: Some(html.to_string()), text: String::new() },
        attachments: vec![attachment],
        ..Message::default()
    }
}

/// The dialog's answer is held until the test sends it, so the selection can change in between.
fn holding_dialog(app: &mut MailApp) -> (mpsc::Receiver<FileDialogRequest>, mpsc::Receiver<mpsc::Sender<Option<Vec<String>>>>) {
    let (asked_tx, asked_rx) = mpsc::channel();
    let (gate_tx, gate_rx) = mpsc::channel();
    app.services.file_dialog = Some(Box::new(move |request| {
        let _ = asked_tx.send(request);
        let (tx, rx) = mpsc::channel();
        let _ = gate_tx.send(tx);
        rx
    }));
    (asked_rx, gate_rx)
}

#[test]
fn a_picture_saved_without_an_id_is_the_one_focused_when_the_dialog_opened() {
    let first_bytes = png([1, 2, 3]);
    let second_bytes = png([9, 8, 7]);
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mailbox.inbox().unwrap();
    let first =
        mailbox.add_message(message(inbox, r#"<img src="cid:shot@example">"#, part("first.png", "shot@example", first_bytes.clone()))).unwrap();
    let second =
        mailbox.add_message(message(inbox, r#"<img src="cid:shot@example">"#, part("second.png", "shot@example", second_bytes.clone()))).unwrap();
    let mut app = MailApp::new(Session::at(mailbox, 1_763_596_800, 0), Services::default());
    let (asked, answers) = holding_dialog(&mut app);
    let dir = std::env::temp_dir().join(format!("mailcraft-save-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kept.png").to_string_lossy().into_owned();

    app.run("mail.select", json!({"id": first})).unwrap();
    app.run("mail.savePicture", json!({"src": "cid:shot@example"})).unwrap();
    assert_eq!(asked.try_recv().unwrap(), FileDialogRequest::Save { name: "first.png".into() });
    app.run("mail.select", json!({"id": second})).unwrap();
    answers.try_recv().unwrap().send(Some(vec![path.clone()])).unwrap();
    super::poll(&mut app).unwrap().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), first_bytes);

    // An id the command already carries is that message, not the one focused while the dialog waits.
    app.run("mail.savePicture", json!({"id": first, "src": "cid:shot@example"})).unwrap();
    assert_eq!(asked.try_recv().unwrap(), FileDialogRequest::Save { name: "first.png".into() });
    answers.try_recv().unwrap().send(Some(vec![path.clone()])).unwrap();
    super::poll(&mut app).unwrap().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), first_bytes);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_a_picture_with_nothing_focused_opens_no_dialog() {
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mailbox.inbox().unwrap();
    mailbox.add_message(message(inbox, r#"<img src="cid:shot@example">"#, part("first.png", "shot@example", png([1, 2, 3])))).unwrap();
    let mut app = MailApp::new(Session::at(mailbox, 1_763_596_800, 0), Services::default());
    let (asked, _) = holding_dialog(&mut app);
    let why = app.run("mail.savePicture", json!({"src": "cid:shot@example"})).unwrap_err();
    assert!(why.contains("select a message first"), "{why}");
    assert!(asked.try_recv().is_err());
}
