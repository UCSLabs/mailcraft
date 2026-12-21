// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Owner-triggered "Load pictures" for HTML signatures (#2971): web images are never fetched
//! automatically on open, compose, or send (nor for Exchange server or linked-file signatures).
//! Clicking Load pictures fetches them once with `keep = false` and stores them inside the
//! signature so previewing, composing, saving drafts, and sending never touch the network.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::tests::{app, window};
use crate::MailApp;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([0x1f, 0x73, 0xb7, 0xff]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn add_imap(a: &mut MailApp, email: &str) -> u64 {
    a.execute("account.add", json!({"email": email, "kind": "imap", "incoming": {"host": "imap.lumen.example"}})).unwrap()["id"].as_u64().unwrap()
}

fn add_html_signature(a: &mut MailApp, name: &str, html: &str) {
    a.execute("signature.set", json!({"name": name, "text": "x"})).unwrap();
    a.execute("signature.html", json!({"name": name, "html": html})).unwrap();
}

fn hook_pictures(a: &mut MailApp, responder: impl Fn(&str) -> Result<Vec<u8>, String> + Send + Sync + 'static) -> Arc<Mutex<Vec<(String, bool)>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let responder = Arc::new(responder);
    a.services.pictures = Some(Box::new(move |url, keep| {
        seen.lock().unwrap().push((url.clone(), keep));
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(responder(&url));
        rx
    }));
    asked
}

#[test]
fn settings_compose_and_send_never_fetch_signature_web_pictures_automatically() {
    let mut a = app();
    let asked = hook_pictures(&mut a, |_| Ok(png(24, 24)));
    let imap = add_imap(&mut a, "sig-owner@lumen.example");
    let html = r#"<p><b>Avery</b><img src="https://cdn.lumen.example/logo.png" width="120" height="40"></p>"#;
    add_html_signature(&mut a, "AutoCheck", html);
    a.execute("signature.defaults", json!({"account": imap, "new": "AutoCheck"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    a.execute("signature.open", json!({"name": "AutoCheck"})).unwrap();

    let mut h = window(a);
    h.run_steps(6);
    assert!(asked.lock().unwrap().is_empty(), "File > Signatures must never fetch automatically");

    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    h.state_mut().execute("mail.new", json!({"account": imap, "to": "bob@lumen.example", "subject": "Hi"})).unwrap();
    h.state_mut().execute("compose.formatHtml", json!({})).unwrap();
    h.run_steps(6);
    assert!(asked.lock().unwrap().is_empty(), "compose must never fetch signature web pictures");

    h.state_mut().execute("compose.send", json!({})).unwrap();
    h.run_steps(4);
    assert!(asked.lock().unwrap().is_empty(), "send must never fetch signature web pictures");
}

#[test]
fn load_pictures_fetches_once_with_keep_false_and_inlines_for_preview_draft_and_send() {
    let mut a = app();
    let sample = png(24, 24);
    let bytes = sample.clone();
    let asked = hook_pictures(&mut a, move |_| Ok(bytes.clone()));
    let imap = add_imap(&mut a, "sig-owner@lumen.example");
    let html = concat!(
        r#"<p><b>Avery</b>"#,
        r#"<img src="https://cdn.lumen.example/logo.png" width="120" height="40">"#,
        r#"<img src="http://cdn.lumen.example/icon.png" width="16" height="16">"#,
        r#"<img src="https://tracker.lumen.example/px.png" width="1" height="1"></p>"#,
    );
    add_html_signature(&mut a, "KeptSig", html);
    a.execute("signature.defaults", json!({"account": imap, "new": "KeptSig"})).unwrap();
    a.execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    a.execute("signature.open", json!({"name": "KeptSig"})).unwrap();

    let mut h = window(a);
    h.run_steps(3);
    assert!(asked.lock().unwrap().is_empty());

    // Owner clicks Load pictures (`ui.signatureLoadPictures`): fetches non-tracking URLs once with keep = false.
    let res = h.state_mut().execute("ui.signatureLoadPictures", json!({})).unwrap();
    assert_eq!(res["loading"], 2);
    h.run_steps(6);

    let calls = asked.lock().unwrap().clone();
    assert_eq!(calls, vec![("https://cdn.lumen.example/logo.png".to_string(), false), ("http://cdn.lumen.example/icon.png".to_string(), false),]);

    // Pictures are kept inside the open signature and saved when leaving Backstage.
    {
        let e = h.state().session.signature_edit.as_ref().unwrap();
        assert!(e.dirty);
        assert_eq!(e.signature.html_pictures().len(), 2);
    }
    h.state_mut().execute("signature.save", json!({})).unwrap();
    assert_eq!(h.state().session.mailbox.signature("KeptSig").unwrap().html_pictures().len(), 2);

    // Compose inserts the signature with inline CID parts and never touches the network again.
    h.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    h.state_mut().execute("mail.new", json!({"account": imap, "to": "bob@lumen.example", "subject": "With Logo"})).unwrap();
    h.state_mut().execute("compose.formatHtml", json!({})).unwrap();
    h.run_steps(6);
    {
        let c = h.state().session.compose.as_ref().unwrap();
        let sig = c.signature.as_ref().unwrap();
        assert_eq!(sig.parts.len(), 2);
        let sig_html = sig.html.as_deref().unwrap();
        assert!(sig_html.contains("src=\"cid:"), "{sig_html}");
        assert!(!sig_html.contains("src=\"https://cdn.lumen.example/logo.png\""), "{sig_html}");
    }

    // Saving and reopening a draft keeps the inline parts without any fetch.
    let saved = h.state_mut().execute("compose.saveDraft", json!({})).unwrap();
    let draft_id = saved["draft"].as_u64().unwrap();
    h.state_mut().execute("compose.close", json!({"discard": true})).unwrap();
    h.state_mut().execute("mail.editDraft", json!({"id": draft_id})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.compose.as_ref().unwrap().signature.as_ref().unwrap().parts.len(), 2);

    // Sending carries both inline parts in the Outbox message and never hits the network.
    h.state_mut().execute("compose.send", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(asked.lock().unwrap().len(), 2);
    let outbox = h.state().session.mailbox.folder_of_kind(imap, mailcraft_model::FolderKind::Outbox).unwrap();
    let sent = h.state().session.mailbox.messages_in(outbox).into_iter().next().unwrap();
    assert_eq!(sent.attachments.iter().filter(|att| att.inline && att.data.as_slice() == sample.as_slice()).count(), 2);
}

#[test]
fn load_pictures_shrinks_oversized_skips_unsupported_and_drops_stale_results() {
    let mut a = app();
    let huge = png(1200, 400);
    // Construct a PNG whose raw bytes exceed MAX_PICTURE_BYTES so `shrink` must run.
    let mut noise = image::RgbaImage::new(900, 500);
    for (x, y, px) in noise.enumerate_pixels_mut() {
        *px = image::Rgba([(x.wrapping_mul(37)) as u8, (y.wrapping_mul(73)) as u8, ((x ^ y).wrapping_mul(19)) as u8, 255]);
    }
    let mut big_png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(noise).write_to(&mut big_png, image::ImageFormat::Png).unwrap();
    let big_png = big_png.into_inner();
    assert!(big_png.len() > mailcraft_model::signature::MAX_PICTURE_BYTES, "fixture must exceed cap (got {})", big_png.len());
    let _ = huge;

    let big_clone = big_png.clone();
    let _asked = hook_pictures(&mut a, move |url| {
        if url.ends_with("svg.svg") { Ok(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec()) } else { Ok(big_clone.clone()) }
    });
    let html = r#"<p><img src="https://cdn.lumen.example/big.png"><img src="https://cdn.lumen.example/svg.svg"></p>"#;
    add_html_signature(&mut a, "ShrinkSig", html);
    a.execute("signature.open", json!({"name": "ShrinkSig"})).unwrap();

    let mut h = window(a);
    h.state_mut().execute("ui.signatureLoadPictures", json!({})).unwrap();
    h.run_steps(6);

    let e = h.state().session.signature_edit.as_ref().unwrap();
    assert_eq!(e.signature.html_pictures().len(), 1);
    assert!(e.signature.html_pictures()[0].data.len() <= mailcraft_model::signature::MAX_PICTURE_BYTES);
    let note = h.state().signature_note.as_ref().unwrap().text.clone();
    assert!(note.contains("skipped") || note.contains("Skipped"), "expected skip note, got {note:?}");

    // Stale in-flight downloads are dropped silently if the HTML changes before completion.
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = Arc::new(Mutex::new(Some(rx)));
    h.state_mut().services.pictures = Some(Box::new(move |_, _| rx.lock().unwrap().take().unwrap_or_else(|| std::sync::mpsc::channel().1)));
    h.state_mut().execute("ui.signatureLoadPictures", json!({})).unwrap();
    h.state_mut().execute("signature.html", json!({"html": r#"<p><img src="https://cdn.lumen.example/other.png"></p>"#})).unwrap();
    tx.send(Ok(png(24, 24))).unwrap();
    h.run_steps(4);
    assert!(h.state().signature_picture_load.is_none());
    assert!(h.state().session.signature_edit.as_ref().unwrap().signature.html_pictures().is_empty());
}

#[test]
fn agents_offline_and_linked_files_cannot_load_signature_pictures() {
    let mut a = app();
    let asked = hook_pictures(&mut a, |_| Ok(png(24, 24)));
    let html = r#"<p><img src="https://cdn.lumen.example/logo.png"></p>"#;
    add_html_signature(&mut a, "OwnerOnlySig", html);
    a.execute("signature.open", json!({"name": "OwnerOnlySig"})).unwrap();

    // Agent access classification is Never and runtime call is refused.
    assert_eq!(mailcraft_engine::agent::access("ui.signatureLoadPictures"), Some(mailcraft_engine::agent::Access::Never));
    a.session.agent = Some(vec![mailcraft_engine::agent::Class::Settings]);
    assert!(a.execute("ui.signatureLoadPictures", json!({})).is_err());
    a.session.agent = None;

    // Offline mode refuses loading.
    a.execute("sync.offline", json!({"value": true})).unwrap();
    assert!(a.execute("ui.signatureLoadPictures", json!({})).is_err());
    a.execute("sync.offline", json!({"value": false})).unwrap();

    // Linked signature file never fetches automatically and refuses Load pictures.
    a.execute("ui.signatureFile", json!({"name": "OwnerOnlySig", "enabled": true})).unwrap();
    assert!(a.execute("ui.signatureLoadPictures", json!({})).is_err());
    let mut h = window(a);
    h.run_steps(4);
    assert!(asked.lock().unwrap().is_empty());
}
