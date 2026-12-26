// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Signatures through commands (R4.5.1): rich text, pictures, the two defaults, and mailboxes
//! from before there were any of these.

use mailcraft_model::rich::Align;
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::{Session, sample};

fn session() -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::at(sample::mailbox(now, 0), now, 0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn png() -> String {
    mailcraft_charset::base64::STANDARD.encode(b"\x89PNG\r\n\x1a\nIHDR....")
}

#[test]
fn embedded_html_signature_keeps_its_style_and_picture_in_drafts_and_sent_mail() {
    let mut s = session();
    let html = format!(
        "<p style=\"line-height:1.2;margin-top:0pt\"><span style=\"font-family:Verdana;color:#35559A;font-size:11.333333px;font-weight:700\">Avery Quinn</span></p>\
         <p><img src=\"data:image/png;base64,{}\" width=\"179\" height=\"38\"></p>\
         <p><a href=\"https://lumen.example\">Lumen Studio</a></p>",
        png()
    );
    run(&mut s, "signature.html", json!({"name": "Standard", "html": html}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    let m = s.mailbox.message(draft).unwrap();
    let draft_html = m.body.html.as_ref().unwrap();
    for kept in [
        "font-family:Verdana",
        "color:#35559A",
        "font-size:11.333333px",
        "font-weight:700",
        "line-height:1.2",
        "https://lumen.example",
        "width=\"179\"",
        "height=\"38\"",
    ] {
        assert!(draft_html.contains(kept), "{kept} missing from {draft_html}");
    }
    assert!(!draft_html.contains("data:"));
    assert_eq!(m.attachments.len(), 1);
    let picture = &m.attachments[0];
    assert!(picture.inline && picture.mime == "image/png");
    assert_eq!(picture.data.as_slice(), b"\x89PNG\r\n\x1a\nIHDR....");
    assert!(draft_html.contains(&format!("src=\"cid:{}\"", picture.content_id)));
    let draft_cid = picture.content_id.clone();
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.attachments.len(), 1);
    assert!(m.body.html.as_ref().unwrap().contains(&format!("src=\"cid:{}\"", m.attachments[0].content_id)));
    assert_ne!(m.attachments[0].content_id, draft_cid);
    assert!(m.body.text.contains("Avery Quinn"));
    let wire = mailcraft_mime_model::write(m, &mailcraft_mime_model::WriteOptions::default());
    assert!(String::from_utf8_lossy(&wire).contains("Content-Type: multipart/related;"));
    let received = mailcraft_mime::parse(&wire);
    assert_eq!(received.attachments.len(), 1);
    assert_eq!(received.attachments[0].data, m.attachments[0].data);
    assert!(received.attachments[0].inline);
    assert!(received.body.html.as_ref().unwrap().contains(&format!("src=\"cid:{}\"", received.attachments[0].content_id)));
}

#[test]
fn embedded_html_signature_adds_no_picture_to_plain_text_or_an_edited_copy() {
    for plain in [true, false] {
        let mut s = session();
        run(
            &mut s,
            "signature.html",
            json!({"name": "Standard", "html": format!("<p>Avery Quinn</p><img src=\"data:image/png;base64,{}\">", png())}),
        );
        run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
        run(&mut s, if plain { "compose.formatPlain" } else { "compose.formatHtml" }, json!({}));
        if !plain {
            run(&mut s, "compose.signatureAsText", json!({"value": true}));
        }
        let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
        let m = s.mailbox.message(id).unwrap();
        assert!(m.attachments.is_empty());
        assert!(m.body.text.contains("Avery Quinn"));
    }
}

#[test]
fn image_only_signature_alt_survives_plain_draft_reopening_and_sending() {
    let mut s = session();
    run(
        &mut s,
        "signature.html",
        json!({"name": "Standard", "html": format!("<html><body><img src=\"data:image/png;base64,{}\" alt=\"Synthetic studio logo\"></body></html>", png())}),
    );
    let fallback = s.mailbox.signature("Standard").unwrap().plain();
    assert_eq!(fallback, "[Synthetic studio logo]");
    run(&mut s, "mail.new", json!({"to": "recipient@example.org", "body": "Hello"}));
    run(&mut s, "compose.formatPlain", json!({}));
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    for _ in 0..2 {
        run(&mut s, "compose.close", json!({}));
        run(&mut s, "mail.editDraft", json!({"id": draft}));
        let c = s.compose.as_ref().unwrap();
        assert_eq!(c.format, crate::BodyFormat::Plain);
        assert_eq!(c.signature.as_ref().unwrap().text.to_plain(), fallback);
        assert!(c.body.plain().contains(&fallback));
        run(&mut s, "compose.saveDraft", json!({}));
        let m = s.mailbox.message(draft).unwrap();
        assert!(m.body.text.contains(&fallback));
        assert_eq!(m.attachments.len(), 1);
        assert!(m.body.html.as_ref().unwrap().contains("alt=\"Synthetic studio logo\""));
    }
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.text.contains(&fallback));
    assert!(m.body.html.is_none() && m.attachments.is_empty());
}

#[test]
fn draft_signature_markers_cannot_expose_hidden_content() {
    for (open, close) in [("<div hidden>", "</div>"), ("<template>", "</template>"), ("<script>", "</script>")] {
        let mut s = session();
        run(&mut s, "mail.new", json!({"to": "recipient@example.org", "body": "Visible message"}));
        run(&mut s, "compose.saveDraft", json!({}));
        let id = s.compose.as_ref().unwrap().draft.unwrap();
        run(&mut s, "compose.close", json!({}));
        s.mailbox.message_mut(id).unwrap().body.html = Some(format!(
            "<html><body><p>Visible message</p>{open}<!--mailcraft-signature--><p>Hidden signature</p><!--/mailcraft-signature-->{close}</body></html>"
        ));
        run(&mut s, "mail.editDraft", json!({"id": id}));
        assert!(s.compose.as_ref().unwrap().body.plain().contains("Visible message"));
        assert!(!s.compose.as_ref().unwrap().body.plain().contains("Hidden signature"));
        run(&mut s, "compose.saveDraft", json!({}));
        assert!(!s.mailbox.message(id).unwrap().body.html.as_ref().unwrap().contains("Hidden signature"));
    }
}

#[test]
fn truncated_draft_signature_keeps_its_picture_as_a_file() {
    for remaining in [1, 4] {
        let part = signature_part("logo@draft.example", b"one");
        let before = format!("<p>{}</p>", "x".repeat(mailcraft_model::rich::MAX_CHARS - remaining));
        let (mut s, draft) = marked_signature_draft(&before, "<p>Bounded signature</p><img src=\"cid:logo@draft.example\">", vec![part.clone()]);
        run(&mut s, "mail.editDraft", json!({"id": draft}));
        let c = s.compose.as_ref().unwrap();
        assert!(c.signature.is_none());
        assert_eq!(c.attachments, vec![part.clone()]);
        run(&mut s, "compose.saveDraft", json!({}));
        assert_eq!(s.mailbox.message(draft).unwrap().attachments, vec![part]);
    }
}

#[test]
fn signature_cid_renaming_keeps_exact_and_encoded_matches_distinct() {
    let first = signature_part("Logo@draft.example", b"one");
    let second = signature_part("logo@draft.example", b"two");
    let html = "<p>Signature</p><img src=\"cid:Logo@draft.example\"><img src=\"cid:logo@draft.example\">\
                <img src=\"cid:%4Cogo@draft.example\"><img src=\"CID:LOGO@draft.example\">";
    let (mut s, draft) = marked_signature_draft("<p>Message</p>", html, vec![first.clone(), second.clone()]);
    for _ in 0..2 {
        run(&mut s, "mail.editDraft", json!({"id": draft}));
        run(&mut s, "compose.saveDraft", json!({}));
        let m = s.mailbox.message(draft).unwrap();
        assert_eq!(m.attachments.len(), 2);
        assert_ne!(m.attachments[0].content_id.to_ascii_lowercase(), m.attachments[1].content_id.to_ascii_lowercase());
        let blocks = mailcraft_html::parse_text(m.body.html.as_ref().unwrap());
        let parts = mailcraft_model::shown::PartIndex::new(&m.attachments);
        let drawn: Vec<_> = mailcraft_html::images(&blocks)
            .into_iter()
            .filter_map(|b| match &b.kind {
                mailcraft_html::BlockKind::Image { src, .. } => Some(parts.find(src).unwrap().1.data.as_slice()),
                _ => None,
            })
            .collect();
        assert_eq!(drawn, vec![first.data.as_slice(), second.data.as_slice(), first.data.as_slice(), first.data.as_slice()]);
        run(&mut s, "compose.close", json!({}));
    }
}

#[test]
fn repeated_signature_sources_are_remapped_together_on_a_collision() {
    let part = signature_part("logo@draft.example", b"one");
    // Separate storage with the same CID leaves a second file outside the restored snapshot.
    let other = signature_part("logo@draft.example", b"two");
    let count = 10_000;
    let html = format!("<p>Signature</p>{}", "<img src=\"cid:logo@draft.example\">".repeat(count));
    let (mut s, draft) = marked_signature_draft("<p>Message</p>", &html, vec![part.clone(), other.clone()]);
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    run(&mut s, "compose.saveDraft", json!({}));
    let m = s.mailbox.message(draft).unwrap();
    assert_eq!(m.attachments.len(), 2);
    assert!(m.attachments.contains(&other));
    let remapped = m.attachments.iter().find(|p| p.data == part.data).unwrap();
    assert_ne!(remapped.content_id, part.content_id);
    let html = m.body.html.as_ref().unwrap();
    assert_eq!(html.matches(&format!("src=\"cid:{}\"", remapped.content_id)).count(), count);
    assert!(!html.contains("src=\"cid:logo@draft.example\""));
}

#[test]
fn many_signature_cid_spellings_are_remapped_in_one_save_and_send() {
    let part = signature_part("picture@draft.example", b"one");
    let other = signature_part("picture@draft.example", b"two");
    let count = 10_000;
    let mut html = String::from("<p>Signature</p>");
    let mut spellings = std::collections::HashSet::new();
    for n in 0..count {
        let mut src = String::from("cid:");
        for (i, c) in "picture".bytes().enumerate() {
            let c = if n & (1 << (i * 2)) == 0 { c } else { c.to_ascii_uppercase() };
            if n & (2 << (i * 2)) == 0 {
                src.push(char::from(c));
            } else {
                src.push_str(&format!("%{c:02X}"));
            }
        }
        src.push_str("@draft.example");
        html.push_str(&format!("<img alt=\"Synthetic logo\" src=\"{src}\" width=\"16\">"));
        spellings.insert(src);
    }
    assert_eq!(spellings.len(), count);
    let (mut s, draft) = marked_signature_draft("<p>Message</p>", &html, vec![part.clone(), other.clone()]);
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert_eq!(s.compose.as_ref().unwrap().signature.as_ref().unwrap().parts.len(), 1);
    for send in [false, true] {
        let result = run(&mut s, if send { "compose.send" } else { "compose.saveDraft" }, json!({}));
        let id = if send { result["id"].as_u64().unwrap() } else { draft };
        let m = s.mailbox.message(id).unwrap();
        assert_eq!(m.attachments.len(), 2);
        assert!(m.attachments.contains(&other));
        let remapped = m.attachments.iter().find(|p| p.data == part.data).unwrap();
        assert_ne!(remapped.content_id, part.content_id);
        let html = m.body.html.as_ref().unwrap();
        assert_eq!(html.matches(&format!("src=\"cid:{}\"", remapped.content_id)).count(), count);
        assert_eq!(html.matches("alt=\"Synthetic logo\"").count(), count);
        assert_eq!(html.matches("width=\"16\"").count(), count);
    }
}

#[test]
fn signature_source_rewrite_preserves_other_attributes_and_text() {
    let source = "cid:logo&amp;mark@draft.example";
    let html = format!(
        "<p>src=\"{source}\" &lt;img src=\"{source}\"&gt;</p>\
         <a href=\"{source}\">Link</a><img alt=\"src=&quot;{source}&quot;\" src=\"{source}\" width=\"16\">\
         <img src=\"cid:other@draft.example\" alt=\"Other\">"
    );
    let replacements = std::collections::HashMap::from([(source.to_string(), "cid:new@draft.example".to_string())]);
    let result = super::compose::remap_signature_sources(&html, &replacements);
    assert_eq!(result, html.replace(&format!(" src=\"{source}\" width"), " src=\"cid:new@draft.example\" width"));
}

fn signature_part(cid: &str, suffix: &[u8]) -> mailcraft_model::Attachment {
    let mut bytes = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    bytes.extend_from_slice(suffix);
    mailcraft_model::Attachment { content_id: cid.to_string(), inline: true, ..mailcraft_model::Attachment::new("synthetic.png", "image/png", bytes) }
}

fn marked_signature_draft(before: &str, signature: &str, parts: Vec<mailcraft_model::Attachment>) -> (Session, u64) {
    let mut s = session();
    run(&mut s, "mail.new", json!({"to": "recipient@example.org", "body": "Message"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    run(&mut s, "compose.close", json!({}));
    let m = s.mailbox.message_mut(draft).unwrap();
    m.body.html = Some(format!("<html><body>{before}<!--mailcraft-signature-->{signature}<!--/mailcraft-signature--></body></html>"));
    m.attachments = parts;
    (s, draft)
}

#[test]
fn reopened_draft_signature_parts_over_the_caps_fall_back_without_a_big_part() {
    let small = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    let mut big = small.clone();
    big.resize(mailcraft_html::MAX_DATA_PICTURE_BYTES.saturating_add(1), 0);
    let too_many = mailcraft_html::MAX_DATA_PICTURES.saturating_add(1);
    // (parts, whether they are restored as the signature's own): two small ones are, as a control.
    for (parts, restored) in [(vec![small.clone(); 2], true), (vec![small; too_many], false), (vec![big], false)] {
        let mut s = session();
        run(&mut s, "mail.new", json!({"to": "recipient@example.org", "body": "Visible message"}));
        run(&mut s, "compose.formatHtml", json!({}));
        run(&mut s, "compose.saveDraft", json!({}));
        let id = s.compose.as_ref().unwrap().draft.unwrap();
        run(&mut s, "compose.close", json!({}));
        let m = s.mailbox.message_mut(id).unwrap();
        let mut imgs = String::new();
        let count = parts.len();
        for (n, data) in parts.into_iter().enumerate() {
            let cid = format!("sig-{}@draft.example", n + 1);
            imgs.push_str(&format!("<img src=\"cid:{cid}\">"));
            m.attachments.push(mailcraft_model::Attachment {
                content_id: cid,
                inline: true,
                ..mailcraft_model::Attachment::new(format!("signature-{n}.png"), "image/png", data)
            });
        }
        m.body.html = Some(format!(
            "<html><body><p>Visible message</p><!--mailcraft-signature--><p>Avery Quinn</p>{imgs}<!--/mailcraft-signature--></body></html>"
        ));
        run(&mut s, "mail.editDraft", json!({"id": id}));
        let c = s.compose.as_ref().unwrap();
        let kept = c.signature.as_ref().map_or(0, |sig| sig.parts.len());
        assert_eq!(kept, if restored { count } else { 0 });
        assert!(c.signature.iter().flat_map(|sig| &sig.parts).all(|p| p.data.len() <= mailcraft_html::MAX_DATA_PICTURE_BYTES));
        assert!(c.pictures.iter().all(|p| p.data.len() <= mailcraft_model::pictures::MAX_PICTURE_BYTES));
        // Refused as the signature's own, they stay the draft's files: nothing is lost.
        assert_eq!(c.attachments.len(), if restored { 0 } else { count });
        assert!(c.body.plain().contains("Visible message"));
        run(&mut s, "compose.saveDraft", json!({}));
    }
}

fn account(s: &Session) -> u64 {
    s.mailbox.default_account().unwrap().id
}

#[test]
fn an_account_has_one_signature_for_new_mail_and_one_for_replies() {
    let mut s = session();
    let a = account(&s);
    // The sample's account is from before there were two: it has "Standard" for both.
    let acct = s.mailbox.account(a).unwrap();
    assert_eq!((acct.signature.as_str(), acct.reply_signature()), ("Standard", "Standard"));
    run(&mut s, "signature.set", json!({"name": "Short", "text": "Avery"}));
    let r = run(&mut s, "signature.defaults", json!({"account": a, "reply": "short"}));
    assert_eq!((r["new"].as_str(), r["reply"].as_str()), (Some("Standard"), Some("Short")));
    // New gets the long one, a reply the short one.
    run(&mut s, "mail.new", json!({"account": a}));
    assert!(s.compose.as_ref().unwrap().body.plain().ends_with("Avery Quinn\nLumen Studio"));
    run(&mut s, "compose.discard", json!({}));
    let id = s.mailbox.messages.values().find(|m| m.account == a).unwrap().id;
    run(&mut s, "mail.select", json!({"id": id}));
    run(&mut s, "mail.reply", json!({}));
    let body = s.compose.as_ref().unwrap().body.plain();
    assert!(body.starts_with("\n\nAvery") && !body.contains("Lumen Studio\n\n"), "{body:?}");
    run(&mut s, "compose.discard", json!({}));
    // None for replies; changing the new one leaves replies alone.
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "signature.defaults", json!({"account": a, "new": "Short"}));
    let acct = s.mailbox.account(a).unwrap();
    assert_eq!((acct.signature.as_str(), acct.reply_signature()), ("Short", ""));
    assert!(s.run("signature.defaults", &json!({"account": a, "new": "Nope"})).is_err());
    // Renaming follows into the accounts; removing leaves them none.
    run(&mut s, "signature.rename", json!({"name": "short", "to": "Brief"}));
    assert_eq!(s.mailbox.account(a).unwrap().signature, "Brief");
    assert!(s.run("signature.rename", &json!({"name": "Brief", "to": "standard"})).is_err());
    run(&mut s, "signature.remove", json!({"name": "Brief"}));
    let acct = s.mailbox.account(a).unwrap();
    assert_eq!((acct.signature.as_str(), acct.reply_signature()), ("", ""));
}

#[test]
fn a_signature_takes_rich_text_pasted_html_and_pictures_within_the_caps() {
    let mut s = session();
    run(
        &mut s,
        "signature.set",
        json!({"name": "Work", "html": "<p><b style=\"color:#1F6FEB\">Avery Quinn</b><br><img src=\"https://example.org/logo.png\">Lumen</p>"}),
    );
    let sig = s.mailbox.signature("work").unwrap();
    // The web picture in the paste is not taken; the colour and the bold are.
    assert_eq!((sig.plain().as_str(), sig.pictures().len()), ("Avery Quinn\nLumen", 0));
    assert_eq!(sig.body().style_at(2).color.as_deref(), Some("#1f6feb"));
    let r = run(&mut s, "signature.picture.add", json!({"name": "Work", "data": png(), "file": "lumen-logo.png"}));
    let id = r["id"].as_u64().unwrap();
    assert_eq!(r["heavy"], false);
    run(&mut s, "signature.picture.set", json!({"name": "Work", "id": id, "width": 120, "alt": "Lumen Studio"}));
    run(&mut s, "signature.layout", json!({"name": "Work", "value": "pictureLeft"}));
    let sig = s.mailbox.signature("Work").unwrap();
    assert_eq!(sig.plain(), "[Lumen Studio]Avery Quinn\nLumen");
    assert_eq!(sig.picture(u32::try_from(id).unwrap()).unwrap().width, Some(120));
    // Not a picture, a web address, and a picture that isn't there.
    let junk = { mailcraft_charset::base64::STANDARD.encode(b"<html>") };
    assert!(s.run("signature.picture.add", &json!({"name": "Work", "data": junk})).unwrap_err().to_string().contains("PNG, JPEG or GIF"));
    assert!(
        s.run("signature.picture.add", &json!({"name": "Work", "path": "https://example.org/logo.png"}))
            .unwrap_err()
            .to_string()
            .contains("not downloaded")
    );
    assert!(s.run("signature.picture.set", &json!({"name": "Work", "id": 99, "width": 10})).is_err());
    run(&mut s, "signature.picture.remove", json!({"name": "Work", "id": id}));
    assert!(s.mailbox.signature("Work").unwrap().pictures().is_empty());
    // A save and an open keep all of it.
    run(&mut s, "signature.picture.add", json!({"name": "Work", "data": png()}));
    let json = serde_json::to_string(&s.mailbox).unwrap();
    let back: mailcraft_model::Mailbox = serde_json::from_str(&json).unwrap();
    assert_eq!(back.signatures, s.mailbox.signatures);
}

#[test]
fn colour_and_font_are_formats_of_the_message() {
    let mut s = session();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.type", json!({"text": "Hello"}));
    run(&mut s, "format.color", json!({"value": "#C00", "from": 0, "to": 5}));
    run(&mut s, "format.font", json!({"value": "georgia", "from": 0, "to": 5}));
    let body = &s.compose.as_ref().unwrap().body;
    let style = body.text().style_at(3);
    assert_eq!((style.color.as_deref(), style.font.as_ref().map(|f| f.label().to_string())), (Some("#cc0000"), Some("Georgia".to_string())));
    assert!(s.run("format.color", &json!({"value": "red"})).is_err());
    // Any family can be asked for (#1493): the engine neither has the fonts of this computer nor
    // guesses at them. What isn't a name at all is refused, and the message is left as it was.
    run(&mut s, "format.font", json!({"value": "Comic Sans", "from": 0, "to": 5}));
    assert_eq!(s.compose.as_ref().unwrap().body.text().style_at(3).font.as_ref().map(|f| f.label()), Some("comic sans"));
    assert!(s.run("format.font", &json!({"value": "!!!"})).is_err());
    assert!(s.run("format.font", &json!({"value": ""})).is_err());
    assert!(s.run("format.font", &json!({"value": "z".repeat(5000)})).is_err());
    assert_eq!(s.compose.as_ref().unwrap().body.text().style_at(3).font.as_ref().map(|f| f.label()), Some("comic sans"));
    run(&mut s, "format.color", json!({"value": null, "from": 0, "to": 5}));
    assert_eq!(s.compose.as_ref().unwrap().body.text().style_at(3).color, None);
}

#[test]
fn a_mailbox_from_before_has_its_signatures_and_defaults_as_they_were() {
    let json = r#"{"accounts": [{"id": 1, "email": "avery@lumen.example", "signature": "Standard"}],
        "signatures": [{"name": "Standard", "text": "Avery Quinn\nLumen Studio"}]}"#;
    let mb: mailcraft_model::Mailbox = serde_json::from_str(json).unwrap();
    let a = mb.account(1).unwrap();
    assert_eq!((a.signature.as_str(), a.reply_signature()), ("Standard", "Standard"));
    assert_eq!(mb.signature("standard").unwrap().plain(), "Avery Quinn\nLumen Studio");
}

/// A signature with a logo beside the words, the default account's for new mail.
fn logo(s: &mut Session) {
    run(s, "signature.set", json!({"name": "Logo", "text": "Avery Quinn\nLumen Studio", "default": true}));
    let id =
        run(s, "signature.picture.add", json!({"name": "Logo", "data": png(), "file": "lumen-logo.png", "alt": "Lumen Studio logo"}))["id"].clone();
    run(s, "signature.picture.set", json!({"name": "Logo", "id": id, "width": 96}));
    run(s, "signature.layout", json!({"name": "Logo", "value": "pictureLeft"}));
}

#[test]
fn a_signature_with_a_logo_goes_out_with_the_picture_inside_the_message() {
    let mut s = session();
    logo(&mut s);
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "subject": "Plan", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap().clone();
    let pic = m.attachments.iter().find(|a| a.inline).expect("the logo goes with the message");
    assert!(pic.content_id.starts_with("sig-") && pic.content_id.ends_with("@mailcraft.invalid") && pic.mime == "image/png");
    let html = m.body.html.clone().unwrap();
    assert!(html.contains(&format!("cid:{}", pic.content_id)) && html.contains("Lumen Studio logo") && html.contains("Hello"), "{html}");
    // The plain-text part has the words, and the picture said in words.
    assert!(m.body.text.starts_with("Hello\n\n[Lumen Studio logo]Avery Quinn\nLumen Studio"), "{:?}", m.body.text);
    // On the wire the picture is part of the HTML, and it reads back.
    let bytes = mailcraft_mime_model::write(&m, &mailcraft_mime_model::WriteOptions::default());
    assert!(String::from_utf8_lossy(&bytes).contains("multipart/related"));
    let back = mailcraft_mime_model::parse(&bytes);
    let read = back.attachments.iter().find(|a| a.content_id == pic.content_id).expect("the picture reads back");
    assert_eq!(read.data, pic.data);
}

#[test]
fn alignment_in_the_open_signature_is_saved_and_goes_out_inside_the_table_and_above_the_picture() {
    let mut s = session();
    logo(&mut s);
    run(&mut s, "signature.open", json!({"name": "Logo"}));
    // The line the logo stands in centred, the next one right.
    run(&mut s, "format.align", json!({"value": "center", "from": 0}));
    run(&mut s, "format.align", json!({"value": "right", "from": 13}));
    run(&mut s, "signature.save", json!({}));
    run(&mut s, "signature.close", json!({}));
    let aligns: Vec<Align> = s.mailbox.signature("Logo").unwrap().body().paragraphs().iter().map(|p| p.align).collect();
    assert_eq!(aligns, [Align::Center, Align::Right]);
    let sent = |s: &mut Session| {
        run(s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
        run(s, "compose.formatHtml", json!({}));
        let id = run(s, "compose.send", json!({}))["id"].as_u64().unwrap();
        s.mailbox.message(id).unwrap().body.html.clone().unwrap()
    };
    // Beside the picture, its lines are aligned inside the text's cell.
    let html = sent(&mut s);
    assert!(
        html.contains("<td style=\"vertical-align:top\">\r\n<div style=\"text-align:center\">Avery Quinn</div>\r\n<div style=\"text-align:right\">Lumen Studio</div>"),
        "{html}"
    );
    // Above the text, the picture is centred as the line it stood in was.
    run(&mut s, "signature.layout", json!({"name": "Logo", "value": "pictureAbove"}));
    let html = sent(&mut s);
    assert!(html.contains("<div style=\"text-align:center\"><img src=\"cid:sig-"), "{html}");
}

/// File › Signatures' bar has the Message tab's Text Highlight Color too (#580, part 3): a
/// highlight in the open signature is saved and goes out with it.
#[test]
fn a_highlight_in_the_open_signature_is_saved_and_goes_out() {
    let mut s = session();
    logo(&mut s);
    run(&mut s, "signature.open", json!({"name": "Logo"}));
    run(&mut s, "format.highlight", json!({"value": "#ffff00", "from": 1, "to": 6}));
    run(&mut s, "signature.save", json!({}));
    run(&mut s, "signature.close", json!({}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let html = s.mailbox.message(id).unwrap().body.html.clone().unwrap();
    assert!(html.contains("<span style=\"background-color:#ffff00\">Avery</span>"), "{html}");
}

#[test]
fn a_plain_text_message_has_the_signature_in_words_and_no_pictures() {
    let mut s = session();
    logo(&mut s);
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatPlain", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.html.is_none() && m.attachments.is_empty());
    assert!(m.body.text.ends_with("[Lumen Studio logo]Avery Quinn\nLumen Studio"), "{:?}", m.body.text);
}

#[test]
fn changing_the_account_swaps_the_signature_unless_the_owner_edited_it() {
    let mut s = session();
    let a = account(&s);
    let b = run(&mut s, "account.add", json!({"email": "ada@example.org", "name": "Ada"}))["id"].as_u64().unwrap();
    let none = run(&mut s, "account.add", json!({"email": "bo@example.org", "name": "Bo"}))["id"].as_u64().unwrap();
    run(&mut s, "signature.set", json!({"name": "Ada", "text": "Ada Byron"}));
    run(&mut s, "signature.defaults", json!({"account": b, "new": "Ada"}));
    run(&mut s, "signature.defaults", json!({"account": none, "new": ""}));
    let body = |s: &Session| s.compose.as_ref().unwrap().body.plain();
    run(&mut s, "mail.new", json!({"account": a, "body": "Hi"}));
    run(&mut s, "compose.set", json!({"account": b}));
    assert_eq!(body(&s), "Hi\n\nAda Byron");
    run(&mut s, "compose.set", json!({"account": none}));
    assert!(!body(&s).contains("Ada"), "{:?}", body(&s));
    run(&mut s, "compose.discard", json!({}));
    // Edited, it stays as the owner made it.
    run(&mut s, "mail.new", json!({"account": b, "body": "Hi"}));
    let end = s.compose.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": ", PhD"}));
    run(&mut s, "compose.set", json!({"account": a}));
    assert_eq!(body(&s), "Hi\n\nAda Byron, PhD");
}

#[test]
fn choosing_a_signature_replaces_the_one_in_the_message() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Short", "text": "Avery"}));
    run(&mut s, "mail.new", json!({"body": "Hi"}));
    run(&mut s, "compose.signature", json!({"name": "Short"}));
    assert_eq!(s.compose.as_ref().unwrap().body.plain(), "Hi\n\nAvery");
    run(&mut s, "compose.signature", json!({}));
    assert_eq!(s.compose.as_ref().unwrap().body.plain(), "Hi\n\nAvery Quinn\nLumen Studio");
    // With none in it, it goes where the caret is.
    run(&mut s, "compose.discard", json!({}));
    run(&mut s, "signature.defaults", json!({"new": ""}));
    run(&mut s, "mail.new", json!({"body": "Hi"}));
    run(&mut s, "compose.select", json!({"from": 2}));
    run(&mut s, "compose.signature", json!({"name": "Short"}));
    assert_eq!(s.compose.as_ref().unwrap().body.plain(), "Hi\nAvery");
}

#[test]
fn a_signature_is_edited_as_a_message_is_and_saved() {
    let mut s = session();
    run(&mut s, "mail.new", json!({}));
    let message = s.compose.as_ref().unwrap().body.text().clone();
    run(&mut s, "signature.open", json!({"name": "standard"}));
    // The editing commands now work on the signature, not on the message.
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": "\nDirector"}));
    run(&mut s, "format.bold", json!({"from": end + 1, "to": end + 9}));
    run(&mut s, "format.color", json!({"value": "#1f4e79"}));
    run(&mut s, "format.font", json!({"value": "Georgia"}));
    assert_eq!(s.compose.as_ref().unwrap().body.text(), &message);
    assert_eq!(s.mailbox.signature("Standard").unwrap().plain(), "Avery Quinn\nLumen Studio");
    // Unsaved, it can't be closed or another opened without saying so.
    run(&mut s, "signature.set", json!({"name": "Short", "text": "Avery"}));
    assert!(s.run("signature.open", &json!({"name": "Short"})).is_err());
    assert!(s.run("signature.close", &json!({})).is_err());
    run(&mut s, "compose.undo", json!({}));
    run(&mut s, "compose.redo", json!({}));
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!(sig.plain(), "Avery Quinn\nLumen Studio\nDirector");
    let last = sig.body().paragraphs().last().unwrap().runs.first().unwrap().style.clone();
    assert!(last.bold && last.color.as_deref() == Some("#1f4e79") && last.font.is_some(), "{last:?}");
    // Saving is a change of the mailbox, and undone as one.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.mailbox.signature("Standard").unwrap().plain(), "Avery Quinn\nLumen Studio");
    run(&mut s, "signature.close", json!({"discard": true}));
    assert!(s.signature_edit.is_none());
    // With it closed, typing goes to the message again.
    run(&mut s, "compose.type", json!({"text": "Hi"}));
    assert!(s.compose.as_ref().unwrap().body.plain().starts_with("Hi"));
}

#[test]
fn pictures_go_in_at_the_caret_of_the_open_signature_and_out_with_it() {
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let r = run(&mut s, "signature.picture.add", json!({"data": png(), "file": "lumen-logo.png"}));
    let id = r["id"].as_u64().unwrap() as u32;
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!(e.body.text().pictures(), [id]);
    assert_eq!(super::signature::picture_places(e.body.text(), id), [0]);
    run(&mut s, "signature.picture.set", json!({"id": id, "width": 120}));
    run(&mut s, "signature.layout", json!({"value": "pictureLeft"}));
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!((sig.pictures().len(), sig.picture(id).unwrap().width, sig.layout), (1, Some(120), mailcraft_model::signature::Layout::PictureLeft));
    // Taken out of the text, it is let go when saved.
    run(&mut s, "signature.picture.remove", json!({"id": id}));
    assert!(s.signature_edit.as_ref().unwrap().body.text().pictures().is_empty());
    run(&mut s, "signature.save", json!({}));
    assert!(s.mailbox.signature("Standard").unwrap().pictures().is_empty());
    // Renaming it follows into the open one; deleting it closes it.
    run(&mut s, "signature.rename", json!({"name": "Standard", "to": "Full"}));
    assert_eq!(s.signature_edit.as_ref().unwrap().signature.name, "Full");
    run(&mut s, "signature.remove", json!({"name": "Full"}));
    assert!(s.signature_edit.is_none());
}

#[test]
fn a_signature_pasted_from_outlook_on_the_web_keeps_its_formatting() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Pasted", "text": ""}));
    run(&mut s, "signature.open", json!({"name": "Pasted"}));
    let html = r#"<div style="font-family: Calibri, Arial, Helvetica, sans-serif; font-size: 12pt; color: rgb(0, 0, 0);"><b>Avery Quinn</b><br><span style="color:#1F4E79">Lumen Studio</span><br><a href="https://lumen.example/">lumen.example</a><br><img src="https://lumen.example/logo.png" alt="logo"></div>"#;
    let r = run(&mut s, "edit.paste", json!({"html": html}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("Insert Picture")), "{r}");
    let text = s.signature_edit.as_ref().unwrap().body.text().clone();
    assert_eq!(text.to_plain(), "Avery Quinn\nLumen Studio\nlumen.example <https://lumen.example/>");
    let runs: Vec<_> = text.paragraphs().iter().flat_map(|p| p.runs.clone()).collect();
    let name = runs.iter().find(|r| r.text == "Avery Quinn").unwrap();
    assert!(name.style.bold && name.style.font == Some(mailcraft_model::rich::Built::Calibri.font()) && name.style.size == Some(12), "{name:?}");
    let org = runs.iter().find(|r| r.text == "Lumen Studio").unwrap();
    assert_eq!(org.style.color.as_deref(), Some("#1f4e79"));
    assert!(runs.iter().any(|r| r.style.link.as_deref() == Some("https://lumen.example/")));
    assert!(text.pictures().is_empty());
}

#[test]
fn a_signature_made_from_details_has_working_links_and_follows_them_until_edited_by_hand() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Card", "text": ""}));
    run(&mut s, "signature.picture.add", json!({"name": "Card", "data": png(), "file": "lumen-logo.png"}));
    let details = json!({"name": "Avery Quinn", "title": "Designer", "organisation": "Lumen Studio", "phone": "+44 (0)20 7946 0000", "mobile": "07700 900000", "email": "avery@lumen.example", "website": "lumen.example", "address": "1 Example Street\nLondon"});
    let r = run(&mut s, "signature.details", json!({"name": "Card", "details": details}));
    assert_eq!((r["laidOut"].as_bool(), r["handEdited"].as_bool()), (Some(true), Some(false)));
    let sig = s.mailbox.signature("Card").unwrap();
    assert_eq!(sig.layout, mailcraft_model::signature::Layout::PictureLeft);
    assert_eq!(sig.body().pictures().len(), 1);
    let html = mailcraft_mime_model::rich::signature_html(sig, &|p| format!("p{}", p.id));
    for link in ["href=\"tel:+442079460000\"", "href=\"tel:07700900000\"", "href=\"mailto:avery@lumen.example\"", "href=\"https://lumen.example\""] {
        assert!(html.contains(link), "{link} in {html}");
    }
    assert!(html.contains("<table") && html.contains("cid:p1"), "{html}");
    // In plain text a number says its link, so it isn't written out again.
    assert!(sig.plain().contains("Phone: +44 (0)20 7946 0000\n") && !sig.plain().contains("<tel:"), "{}", sig.plain());
    // Changing a detail lays it out again.
    let mut changed = details.clone();
    changed["title"] = json!("Director");
    run(&mut s, "signature.details", json!({"name": "Card", "details": changed}));
    assert!(s.mailbox.signature("Card").unwrap().plain().contains("Director"));
    // After a hand edit the details are kept but no longer lay it out, until the owner starts again.
    run(&mut s, "signature.open", json!({"name": "Card"}));
    // (The logo is the first paragraph.)
    run(&mut s, "compose.select", json!({"from": 2}));
    run(&mut s, "compose.type", json!({"text": "Dr "}));
    changed["title"] = json!("Partner");
    let r = run(&mut s, "signature.details", json!({"details": changed}));
    assert_eq!((r["laidOut"].as_bool(), r["handEdited"].as_bool()), (Some(false), Some(true)));
    let e = s.signature_edit.as_ref().unwrap();
    assert!(e.body.plain().contains("Dr Avery") && !e.body.plain().contains("Partner"));
    assert_eq!(e.signature.details.as_ref().unwrap().title, "Partner");
    let r = run(&mut s, "signature.details", json!({"details": changed, "restart": true}));
    assert_eq!(r["laidOut"].as_bool(), Some(true));
    let e = s.signature_edit.as_ref().unwrap();
    assert!(e.body.plain().contains("Partner") && !e.body.plain().contains("Dr "));
    // Starting again is one step of the editor's undo.
    run(&mut s, "compose.undo", json!({}));
    assert!(s.signature_edit.as_ref().unwrap().body.plain().contains("Dr Avery"));
    run(&mut s, "signature.save", json!({}));
    assert!(s.mailbox.signature("Card").unwrap().details.is_some());
    // Junk is refused.
    assert!(s.run("signature.details", &json!({"name": "Card", "details": "x"})).is_err());
}

/// A signature laid out by a signature generator: a table, a logo on the web, and what a hostile
/// paste could carry along.
const GENERATED: &str = r#"<html><head><style>td{color:red}</style><script>alert(1)</script></head><body>
<table cellpadding="0" style="font-family:Arial"><tr><td style="padding-right:12px"><img src="https://logo.example/lumen.png" width="80" alt="Lumen Studio" onerror="alert(2)"></td>
<td><b>Avery Quinn</b><br><a href="https://lumen.example">lumen.example</a> <a href="javascript:alert(3)">click</a><img src="https://track.example/p.gif" width="1" height="1"></td></tr></table></body></html>"#;

#[test]
fn an_html_signature_goes_out_as_written_cleaned_of_what_runs_or_tracks() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    let sig = s.mailbox.signature("Generated").unwrap();
    assert_eq!(sig.html(), Some(GENERATED));
    // A message being written shows its words.
    assert!(sig.plain().contains("Avery Quinn"), "{:?}", sig.plain());
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "subject": "Plan", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    let html = m.body.html.clone().unwrap();
    assert!(html.contains("<table") && html.contains("https://logo.example/lumen.png") && html.contains("padding-right:12px"), "{html}");
    assert!(html.contains("Hello") && html.contains("https://lumen.example"), "{html}");
    for gone in ["<script", "alert", "<style", "onerror", "javascript:", "track.example"] {
        assert!(!html.contains(gone), "{gone} in {html}");
    }
    assert!(m.attachments.is_empty());
    assert!(m.body.text.starts_with("Hello\n\n") && m.body.text.contains("Avery Quinn"), "{:?}", m.body.text);
}

#[test]
fn an_html_signature_edited_in_the_message_goes_out_as_edited() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    // Shown as it goes out, it is out of reach until the owner chooses to edit it as text.
    run(&mut s, "compose.signatureAsText", json!({"value": true}));
    let end = s.compose.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": " PhD"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let html = s.mailbox.message(id).unwrap().body.html.clone().unwrap();
    assert!(html.contains("PhD") && !html.contains("<table"), "{html}");
    // In plain text, the words alone.
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatPlain", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(m.body.html.is_none() && m.body.text.contains("Avery Quinn") && !m.body.text.contains('<'), "{:?}", m.body.text);
}

/// Chosen to be edited as text, an HTML signature goes out as its simpler copy, though unedited;
/// going back to the HTML takes the caret out of the copy, which is then no longer shown.
#[test]
fn an_html_signature_chosen_as_text_goes_out_as_text_and_back_leaves_the_caret_in_the_text() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.signatureAsText", json!({"value": true}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.signature_unedited() && c.signature_html().is_none());
    // Back to the HTML, with the caret at the end of the text, in the copy.
    let end = c.body.text().len();
    let start = c.body.text().signature_start().unwrap();
    run(&mut s, "compose.select", json!({"from": 2, "to": end}));
    run(&mut s, "compose.signatureAsText", json!({"value": false}));
    let c = s.compose.as_ref().unwrap();
    assert_eq!((c.body.selection().anchor, c.body.selection().head), (2, start - 1));
    assert!(c.signature_html().is_some());
    run(&mut s, "compose.type", json!({"text": "!"}));
    assert!(s.compose.as_ref().unwrap().signature_unedited());
    // As text, it goes out as the copy.
    run(&mut s, "compose.signatureAsText", json!({"value": true}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let html = s.mailbox.message(id).unwrap().body.html.clone().unwrap();
    assert!(html.contains("Avery Quinn") && !html.contains("padding-right:12px"), "{html}");
    // Once the copy is edited, there is no way back to the HTML; without one, nothing to choose.
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.signatureAsText", json!({"value": true}));
    let end = s.compose.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": " PhD"}));
    assert!(s.run("compose.signatureAsText", &json!({"value": false})).is_err());
    run(&mut s, "signature.set", json!({"name": "Plain", "text": "Avery", "default": true}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    assert!(s.run("compose.signatureAsText", &json!({"value": true})).is_err());
}

#[test]
fn a_drafts_stylesheet_keeps_hidden_signature_text_out_of_the_editor_and_send() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Styled", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Styled", "html": "<p>Visible sign-off</p><blockquote>Template note</blockquote>"}));
    run(&mut s, "mail.new", json!({"to": "kit@example.org", "subject": "Draft", "body": "Hello Kit"}));
    let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    let message = s.mailbox.message_mut(draft).unwrap();
    let html = message.body.html.as_mut().unwrap();
    assert!(html.contains("Template note"));
    *html = html.replacen("</head>", "<style>blockquote { display: none; }</style></head>", 1);

    run(&mut s, "mail.editDraft", json!({"id": draft}));
    let compose = s.compose.as_ref().unwrap();
    let shown = compose.body.plain();
    assert!(shown.contains("Hello Kit") && shown.contains("Visible sign-off"), "{shown}");
    assert!(!shown.contains("Template note"), "{shown}");
    assert!(compose.signature_html_shown().is_none_or(|html| !html.contains("Template note")));

    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.mailbox.message(sent).unwrap();
    let body = &sent.body.text;
    let html = sent.body.html.as_deref().unwrap();
    assert!(body.contains("Visible sign-off") && html.contains("Visible sign-off"));
    assert!(!body.contains("Template note") && !html.contains("Template note"));
}

/// The caret never stays in an HTML signature shown as it goes out, however it got there: the
/// next key typed would edit the signature, and its simpler copy would go out in its place.
#[test]
fn a_caret_never_stays_in_an_html_signature_that_is_not_shown() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    let caret = |s: &Session| {
        let sel = s.compose.as_ref().unwrap().body.selection();
        (sel.anchor, sel.head)
    };
    // In Plain the signature is text, and Ctrl+End goes to its end; then HTML.
    run(&mut s, "compose.formatPlain", json!({}));
    let end = s.compose.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.formatHtml", json!({}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.signature_html_shown().is_some());
    let text_end = c.body.text().signature_start().unwrap() - 1;
    assert_eq!(caret(&s), (text_end, text_end));
    // An agent's selection into it, and typing after it.
    run(&mut s, "compose.select", json!({"from": 2, "to": end}));
    assert_eq!(caret(&s), (2, text_end));
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": "!"}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.signature_unedited() && c.body.text().text().starts_with("Hello\n!\nAvery Quinn"), "{:?}", c.body.text().text());
    // Nor does an undo put it back there.
    run(&mut s, "edit.undo", json!({}));
    let c = s.compose.as_ref().unwrap();
    assert!(caret(&s).1 < c.body.text().signature_start().unwrap());
}

#[test]
fn an_html_signature_is_rich_text_again_with_its_words_and_refuses_what_it_would_lose() {
    let mut s = session();
    // A logo alone still has a place in the message: its description.
    run(&mut s, "signature.set", json!({"name": "Logo", "text": ""}));
    run(&mut s, "signature.html", json!({"name": "Logo", "html": r#"<img src="https://logo.example/l.png" alt="Lumen Studio">"#}));
    assert_eq!(s.mailbox.signature("Logo").unwrap().plain(), "[Lumen Studio]");
    run(&mut s, "signature.html", json!({"name": "Logo", "html": null}));
    let sig = s.mailbox.signature("Logo").unwrap();
    assert!(sig.html().is_none() && sig.plain() == "[Lumen Studio]");
    // One with pictures would lose them; too much HTML is refused; nothing changes.
    logo(&mut s);
    assert!(s.run("signature.html", &json!({"name": "Logo", "html": "<b>Avery</b>"})).is_err());
    assert!(s.mailbox.signature("Logo").unwrap().html().is_none() && s.mailbox.signature("Logo").unwrap().pictures().len() == 1);
    let big = "x".repeat(mailcraft_model::signature::MAX_HTML + 1);
    assert!(s.run("signature.html", &json!({"name": "Standard", "html": big})).is_err());
    assert!(s.run("signature.html", &json!({"name": "Standard", "html": 7})).is_err());
    assert!(s.mailbox.signature("Standard").unwrap().html().is_none());
}

#[test]
fn the_open_signature_becomes_html_and_is_saved() {
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "signature.html", json!({"html": "<p><b>Avery Quinn</b></p>"}));
    let e = s.signature_edit.as_ref().unwrap();
    assert!(e.dirty && e.body.text().to_plain() == "Avery Quinn" && e.signature.html().is_some());
    // Saved, it keeps its HTML.
    run(&mut s, "signature.save", json!({}));
    assert_eq!(s.mailbox.signature("Standard").unwrap().html(), Some("<p><b>Avery Quinn</b></p>"));
}

#[test]
fn new_words_for_an_html_signature_make_it_rich_text_and_the_message_says_them_alone() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "", "default": true}));
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    // Through a command: the old table goes with the old words.
    run(&mut s, "signature.set", json!({"name": "Generated", "text": "Jo Bloggs"}));
    assert!(s.mailbox.signature("Generated").unwrap().html().is_none());
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    let html = m.body.html.clone().unwrap();
    assert!(html.contains("Jo Bloggs") && !html.contains("<table") && !html.contains("Avery Quinn"), "{html}");
    assert!(m.body.text.contains("Jo Bloggs") && !m.body.text.contains("Avery Quinn"), "{:?}", m.body.text);
    // Edited while open and saved: the same.
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    run(&mut s, "signature.open", json!({"name": "Generated"}));
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": " PhD"}));
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Generated").unwrap();
    assert!(sig.html().is_none() && sig.plain().contains("PhD"), "{:?}", sig.plain());
    // Opened and saved unchanged, it stays HTML.
    run(&mut s, "signature.html", json!({"name": "Generated", "html": GENERATED}));
    run(&mut s, "signature.save", json!({}));
    assert_eq!(s.mailbox.signature("Generated").unwrap().html(), Some(GENERATED));
}

#[test]
fn a_signature_in_the_fixed_width_font_is_kept_in_it() {
    // #969: text art in a signature keeps its font through a save and the mailbox file.
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "standard"}));
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "format.font", json!({"value": "courier new", "from": 0, "to": end}));
    run(&mut s, "signature.save", json!({}));
    let json = serde_json::to_string(&s.mailbox).unwrap();
    let back: mailcraft_model::Mailbox = serde_json::from_str(&json).unwrap();
    let first = back.signature("Standard").unwrap().body().paragraphs().first().unwrap().runs.first().unwrap().style.font.clone();
    assert_eq!(first.as_ref().map(|f| f.label()), Some("Courier New"));
}

/// "Standard" open, with a picture described "Lumen Studio logo" at its start; its id.
fn open_with_logo(s: &mut Session) -> u32 {
    run(s, "signature.open", json!({"name": "Standard"}));
    run(s, "compose.select", json!({"from": 0}));
    let id = run(s, "signature.picture.add", json!({"data": png(), "file": "lumen-logo.png", "alt": "Lumen Studio logo"}))["id"].as_u64();
    u32::try_from(id.unwrap()).unwrap()
}

fn open_pictures(s: &Session) -> Vec<u32> {
    s.signature_edit.as_ref().unwrap().body.text().pictures()
}

#[test]
fn a_picture_of_the_open_signature_is_moved_by_cut_and_paste_and_saved_where_it_went() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    run(&mut s, "signature.picture.set", json!({"id": id, "width": 96}));
    let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    assert_eq!(cut["text"], "[Lumen Studio logo]");
    assert!(cut["html"].as_str().unwrap().contains("<img src=\"cid:sig-"), "{cut}");
    assert!(open_pictures(&s).is_empty());
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    let out = run(&mut s, "edit.paste", json!({"html": cut["html"], "text": cut["text"]}));
    assert!(out.get("note").is_none(), "nothing was left out: {out}");
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!(sig.plain(), "Avery Quinn\nLumen Studio[Lumen Studio logo]");
    assert_eq!((sig.pictures().len(), sig.picture(id).and_then(|p| p.width)), (1, Some(96)));
    assert_eq!(super::signature::picture_places(sig.body(), id), [end]);
}

/// A picture of the open signature cut, then pasted back beside a picture written into the paste
/// (a copy in the reading pane, #2275): both stand in the text and both are kept, each with its
/// own bytes.
#[test]
fn a_cut_picture_of_the_open_signature_pasted_back_beside_a_written_one_keeps_both() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let logo = s.signature_edit.as_ref().unwrap().signature.picture(id).map(|p| p.data.to_vec()).unwrap();
    let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    let written = png_of(7, 0);
    let html = format!("{}<img src=\"data:image/png;base64,{written}\" alt=\"Badge\">", cut["html"].as_str().unwrap());
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    let out = run(&mut s, "edit.paste", json!({"html": html}));
    assert!(out.get("note").is_none(), "nothing was left out: {out}");
    let shown = open_pictures(&s);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0], id);
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!(sig.picture(id).map(|p| p.data.to_vec()), Some(logo), "the cut picture is kept");
    let badge = mailcraft_charset::base64::STANDARD.decode(&written).unwrap();
    assert_eq!(sig.picture(shown[1]).map(|p| p.data.to_vec()), Some(badge), "the written one is kept");
}

#[test]
fn a_pasted_img_the_signature_does_not_hold_is_left_out_and_said() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let own = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}))["html"].as_str().unwrap().to_string();
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    // Its own picture comes back, and nothing is said.
    run(&mut s, "compose.select", json!({"from": end}));
    let out = run(&mut s, "edit.paste", json!({"html": own}));
    assert!(out.get("note").is_none(), "{out}");
    assert_eq!(open_pictures(&s), [id, id]);
    // A picture of the web, one it doesn't hold, and its own named as a message's are left out,
    // and that is said; its own beside them comes.
    let as_message = own.replace("cid:sig-", "cid:pic-");
    let pasted = format!(
        "<div>x<img src=\"https://example.org/logo.png\"><img src=\"cid:sig-{}.0123456789abcdef@mailcraft.invalid\"></div>{as_message}{own}",
        id + 1
    );
    let out = run(&mut s, "edit.paste", json!({"html": pasted}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    assert_eq!(open_pictures(&s), [id, id, id]);
}

#[test]
fn a_message_picture_alone_pasted_into_a_signature_leaves_its_text_as_it_was_and_says_why() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let own = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    let before = s.signature_edit.as_ref().unwrap().body.text().clone();
    // A message's picture, as a copy of it gives it: the HTML and the picture's description beside
    // it. With no message being written that holds it, the picture is left out, and its
    // description doesn't come in its place.
    let html = own["html"].as_str().unwrap().replace("cid:sig-", "cid:pic-");
    run(&mut s, "compose.select", json!({"from": 0}));
    let out = run(&mut s, "edit.paste", json!({"html": html, "text": own["text"]}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    assert_eq!(s.signature_edit.as_ref().unwrap().body.text(), &before);
    assert_eq!(open_pictures(&s), [id]);
}

#[test]
fn a_picture_copied_in_the_message_goes_into_the_open_signature_and_one_of_a_signature_into_another_and_into_the_message() {
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Short", "text": "Avery"}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let chart = b"\x89PNG\r\n\x1a\nIHDR....chart".to_vec();
    let data = mailcraft_charset::base64::STANDARD.encode(&chart);
    run(&mut s, "insert.picture", json!({"data": data, "file": "chart.png", "alt": "Sales", "width": 120}));
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let copied = run(&mut s, "edit.copy", json!({}));
    let html = copied["html"].as_str().unwrap().to_string();
    // File › Signatures, the message still being written.
    let logo = open_with_logo(&mut s);
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    // Named with other bytes than the message's picture has, it is left out, and that is said.
    let fp = super::format::fingerprint(&chart);
    let forged = html.replace(&fp, "0123456789abcdef");
    let out = run(&mut s, "edit.paste", json!({"html": forged, "text": copied["text"]}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    assert_eq!(open_pictures(&s), [logo]);
    // As the copy names it, it comes as a new picture of the signature, as wide and described.
    let out = run(&mut s, "edit.paste", json!({"html": html, "text": copied["text"]}));
    assert!(out.get("note").is_none(), "{out}");
    let shown = open_pictures(&s);
    assert_eq!(shown.len(), 2);
    let e = s.signature_edit.as_ref().unwrap();
    let got = e.signature.picture(shown[1]).unwrap();
    assert_eq!((got.data.as_slice(), got.alt.as_str(), got.width), (chart.as_slice(), "Sales", Some(120)));
    assert_ne!(shown[1], logo);
    // Saved, its logo copied there goes into another signature, and into the message.
    run(&mut s, "signature.save", json!({}));
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let logo_copied = run(&mut s, "edit.copy", json!({}));
    run(&mut s, "signature.close", json!({}));
    run(&mut s, "signature.open", json!({"name": "Short"}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"html": logo_copied["html"], "text": logo_copied["text"]}));
    let e = s.signature_edit.as_ref().unwrap();
    let pictures = e.body.text().pictures();
    assert_eq!(pictures.len(), 1, "{:?}", e.body.plain());
    assert_eq!(e.signature.picture(pictures[0]).unwrap().alt, "Lumen Studio logo");
    run(&mut s, "signature.close", json!({"discard": true}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"html": logo_copied["html"], "text": logo_copied["text"]}));
    let c = s.compose.as_ref().unwrap();
    let shown = c.body.text().pictures();
    assert_eq!(shown.len(), 2, "{:?}", c.body.plain());
    let alts: Vec<&str> = shown.iter().filter_map(|id| c.pictures.iter().find(|p| p.id == *id)).map(|p| p.alt.as_str()).collect();
    assert_eq!(alts, ["Lumen Studio logo", "Sales"]);
}

#[test]
fn a_picture_copied_in_the_message_without_a_description_comes_into_the_open_signature_without_one() {
    let mut s = session();
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "insert.picture", json!({"data": png(), "file": "chart.png", "alt": ""}));
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    let e = s.signature_edit.as_ref().unwrap();
    let shown = e.body.text().pictures();
    assert_eq!(shown.len(), 1, "{:?}", e.body.plain());
    assert_eq!(e.signature.picture(shown[0]).unwrap().alt, "");
}

/// A PNG of `w` x `h` of noise, which hardly compresses: a photo's bytes.
fn photo(w: u32, h: u32) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let rgb: Vec<u8> = (0..w * h * 3)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 56) as u8
        })
        .collect();
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).unwrap();
    out
}

#[test]
fn a_photo_copied_in_the_message_over_a_signatures_cap_comes_into_the_open_signature_made_smaller() {
    let mut s = session();
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let big = photo(900, 700);
    assert!(big.len() > mailcraft_model::signature::MAX_PICTURE_BYTES);
    let data = mailcraft_charset::base64::STANDARD.encode(&big);
    run(&mut s, "insert.picture", json!({"data": data, "file": "photo.png", "alt": "Team"}));
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let copied = run(&mut s, "edit.copy", json!({}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let out = run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    assert!(out.get("note").is_none(), "{out}");
    let e = s.signature_edit.as_ref().unwrap();
    let shown = e.body.text().pictures();
    assert_eq!(shown.len(), 1, "{:?}", e.body.plain());
    let p = e.signature.picture(shown[0]).unwrap();
    let (w, _) = image::ImageReader::new(std::io::Cursor::new(p.data.as_slice())).with_guessed_format().unwrap().into_dimensions().unwrap();
    assert!(p.data.len() <= mailcraft_model::signature::MAX_PICTURE_BYTES && w <= 600 && p.alt == "Team", "{} {w}", p.data.len());
    // Saved, it stays.
    run(&mut s, "signature.save", json!({}));
    assert_eq!(s.mailbox.signature("Standard").unwrap().pictures().len(), 1);
}

/// The open message's first picture as a copy of it gives it, after `data` (base64) is put in.
fn copied_from_message(s: &mut Session, data: &str) -> Value {
    run(s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(s, "compose.formatHtml", json!({}));
    run(s, "compose.select", json!({"from": 0}));
    run(s, "insert.picture", json!({"data": data, "file": "picture", "alt": "Team"}));
    run(s, "compose.select", json!({"from": 0, "to": 1}));
    run(s, "edit.copy", json!({}))
}

#[test]
fn a_small_webp_copied_in_the_message_comes_into_the_open_signature_as_a_kind_it_takes() {
    use image::ImageEncoder as _;
    let mut s = session();
    let mut webp = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut webp).write_image(&[200u8; 8 * 8 * 4], 8, 8, image::ExtendedColorType::Rgba8).unwrap();
    let copied = copied_from_message(&mut s, &mailcraft_charset::base64::STANDARD.encode(&webp));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let out = run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    assert!(out.get("note").is_none(), "{out}");
    let e = s.signature_edit.as_ref().unwrap();
    let shown = e.body.text().pictures();
    assert_eq!(shown.len(), 1, "{:?}", e.body.plain());
    assert!(matches!(e.signature.picture(shown[0]).unwrap().mime.as_str(), "image/png" | "image/jpeg"));
}

#[test]
fn a_photo_named_many_times_in_a_paste_into_a_full_signature_is_left_out_in_a_moment() {
    let mut s = session();
    let copied = copied_from_message(&mut s, &mailcraft_charset::base64::STANDARD.encode(photo(900, 700)));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    for n in 0..mailcraft_model::signature::MAX_PICTURES {
        run(&mut s, "compose.select", json!({"from": 0}));
        let n = u8::try_from(n).unwrap();
        let data = mailcraft_charset::base64::STANDARD.encode([b"\x89PNG\r\n\x1a\nIHDR....logo".as_slice(), &[n]].concat());
        run(&mut s, "signature.picture.add", json!({"data": data, "file": "logo.png"}));
    }
    let many = copied["html"].as_str().unwrap().repeat(3000);
    let before = s.signature_edit.as_ref().unwrap().signature.pictures().len();
    let started = std::time::Instant::now();
    // It doesn't fit, so it is left out, and that is said; nothing is decoded for it.
    let out = run(&mut s, "edit.paste", json!({"html": many}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    assert_eq!(s.signature_edit.as_ref().unwrap().signature.pictures().len(), before);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
    // With room for pictures but not for its bytes (two large ones taking most of what a
    // signature's pictures may weigh), a photo named many times, described otherwise each time,
    // is made smaller once, found not to fit, and left out each time without being made again.
    run(&mut s, "signature.close", json!({"discard": true}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    for (n, side) in [(1u32, 270u32), (2, 270)] {
        run(&mut s, "compose.select", json!({"from": 0}));
        let mut heavy = photo(side, side);
        heavy.extend(std::iter::repeat_n(0u8, usize::try_from(n).unwrap()));
        assert!(heavy.len() <= mailcraft_model::signature::MAX_PICTURE_BYTES && heavy.len() > 200 * 1024, "{}", heavy.len());
        run(&mut s, "signature.picture.add", json!({"data": mailcraft_charset::base64::STANDARD.encode(&heavy), "file": "heavy.png"}));
    }
    let html = copied["html"].as_str().unwrap();
    let many: String = (0..3000).map(|n| html.replace("alt=\"Team\"", &format!("alt=\"Team {n}\""))).collect();
    assert!(many.contains("Team 2999"));
    let started = std::time::Instant::now();
    let out = run(&mut s, "edit.paste", json!({"html": many}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
    // With room for it, a photo named many times is made smaller once, and shown as often as the
    // signature may.
    run(&mut s, "signature.close", json!({"discard": true}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let room = mailcraft_model::signature::MAX_PICTURES;
    let started = std::time::Instant::now();
    run(&mut s, "edit.paste", json!({"html": copied["html"].as_str().unwrap().repeat(room)}));
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!((e.body.text().pictures().len(), e.signature.pictures().len()), (room, 1));
}

#[test]
fn the_same_picture_in_two_signatures_described_otherwise_comes_into_the_message_as_the_one_copied() {
    let mut s = session();
    for (name, alt) in [("First", "First logo"), ("Second", "Second logo")] {
        run(&mut s, "signature.set", json!({"name": name, "text": "Avery"}));
        run(&mut s, "signature.picture.add", json!({"name": name, "data": png(), "file": "logo.png", "alt": alt}));
    }
    run(&mut s, "signature.open", json!({"name": "Second"}));
    let at = s.signature_edit.as_ref().unwrap().body.plain().chars().position(|c| c == mailcraft_model::rich::OBJECT).unwrap();
    let copied = run(&mut s, "edit.copy", json!({"from": at, "to": at + 1}));
    run(&mut s, "signature.close", json!({}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    let c = s.compose.as_ref().unwrap();
    let shown = c.body.text().pictures();
    assert_eq!(shown.len(), 1, "{:?}", c.body.plain());
    assert_eq!(c.pictures.iter().find(|p| p.id == shown[0]).unwrap().alt, "Second logo");
}

#[test]
fn pictures_copied_in_the_message_past_the_room_the_open_signature_has_come_as_far_as_it_holds_and_the_rest_are_said() {
    let mut s = session();
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.formatHtml", json!({}));
    for n in [1u8, 2] {
        run(&mut s, "compose.select", json!({"from": 0}));
        let data = mailcraft_charset::base64::STANDARD.encode([b"\x89PNG\r\n\x1a\nIHDR....".as_slice(), &[n]].concat());
        run(&mut s, "insert.picture", json!({"data": data, "file": "chart.png", "alt": format!("Chart {n}")}));
    }
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 2}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let most = mailcraft_model::signature::MAX_PICTURES;
    for n in 0..most - 1 {
        run(&mut s, "compose.select", json!({"from": 0}));
        let n = u8::try_from(n).unwrap();
        let data = mailcraft_charset::base64::STANDARD.encode([b"\x89PNG\r\n\x1a\nIHDR....logo".as_slice(), &[n]].concat());
        run(&mut s, "signature.picture.add", json!({"data": data, "file": "logo.png"}));
    }
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    // They are copies, still in the message: as pictures written into the HTML, one that doesn't
    // fit is left out, and that is said, rather than the paste refused.
    let out = run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{out}");
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!((e.body.text().pictures().len(), e.signature.pictures().len()), (most, most));
    assert_eq!(s.compose.as_ref().unwrap().body.text().pictures().len(), 2);
}

#[test]
fn a_picture_pasted_as_often_as_the_open_signature_holds_is_cut_and_pasted_back_whole_and_no_more_go_in() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    let most = mailcraft_model::signature::MAX_PICTURES;
    for _ in 1..most {
        run(&mut s, "compose.select", json!({"from": 0}));
        run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    }
    assert_eq!(open_pictures(&s), vec![id; most]);
    // Each time its text shows a picture counts: one more is refused, pasted or new, and changes
    // nothing.
    let before = s.signature_edit.as_ref().unwrap().body.text().clone();
    let e = s.run("edit.paste", &json!({"html": copied["html"], "text": copied["text"]})).unwrap_err();
    assert!(e.to_string().contains("at most 10 pictures"), "{e}");
    let e = s.run("signature.picture.add", &json!({"data": png(), "file": "badge.png"})).unwrap_err();
    assert!(e.to_string().contains("at most 10 pictures"), "{e}");
    assert_eq!(s.signature_edit.as_ref().unwrap().body.text(), &before);
    // So all of them cut come back, every one, and are saved.
    let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": most}));
    assert!(open_pictures(&s).is_empty());
    run(&mut s, "edit.paste", json!({"html": cut["html"], "text": cut["text"]}));
    assert_eq!(open_pictures(&s), vec![id; most]);
    run(&mut s, "signature.save", json!({}));
    assert_eq!(s.mailbox.signature("Standard").unwrap().body().pictures(), vec![id; most]);
}

#[test]
fn a_new_picture_over_one_selected_when_the_open_signature_shows_as_many_as_it_holds_takes_its_place_and_one_put_at_a_place_is_refused() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    let most = mailcraft_model::signature::MAX_PICTURES;
    for _ in 1..most {
        run(&mut s, "compose.select", json!({"from": 0}));
        run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    }
    // Over one of them, a new picture takes its place: as many are shown as before, and saved.
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let badge = mailcraft_charset::base64::STANDARD.encode(b"\x89PNG\r\n\x1a\nIHDR....badge");
    let new = run(&mut s, "signature.picture.add", json!({"data": badge, "file": "badge.png"}))["id"].as_u64().unwrap();
    let shown = open_pictures(&s);
    assert_eq!(shown.len(), most);
    assert_eq!((shown[0], shown.iter().filter(|p| **p == id).count()), (u32::try_from(new).unwrap(), most - 1));
    // Put at a place, it is one more, whatever is selected.
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let before = s.signature_edit.as_ref().unwrap().body.text().clone();
    let e = s.run("signature.picture.add", &json!({"data": png(), "file": "seal.png", "at": 0})).unwrap_err();
    assert!(e.to_string().contains("at most 10 pictures"), "{e}");
    assert_eq!(s.signature_edit.as_ref().unwrap().body.text(), &before);
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!((sig.body().pictures().len(), sig.pictures().len()), (most, 2));
}

/// A picture's bytes, told apart by `n`, `len` bytes long when that is more than its header.
fn png_of(n: u8, len: usize) -> String {
    let mut bytes = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    bytes.push(n);
    bytes.resize(len.max(bytes.len()), 0);
    mailcraft_charset::base64::STANDARD.encode(&bytes)
}

#[test]
fn a_new_picture_over_one_selected_when_the_open_signature_holds_as_many_different_pictures_as_it_may_is_refused_and_changes_nothing() {
    let most = mailcraft_model::signature::MAX_PICTURES;
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    for n in 1..=most {
        run(&mut s, "signature.picture.add", json!({"data": png_of(u8::try_from(n).unwrap(), 0), "file": "badge.png", "at": 0}));
    }
    assert_eq!(open_pictures(&s).len(), most);
    // Over one of them, a new one would let go of the one it replaces, which undo could not bring
    // back: refused, as any new picture at the cap is, and nothing changes.
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let (text, held) = (s.signature_edit.as_ref().unwrap().body.text().clone(), s.signature_edit.as_ref().unwrap().signature.pictures().to_vec());
    let e = s.run("signature.picture.add", &json!({"data": png_of(0, 0), "file": "seal.png"})).unwrap_err();
    assert!(e.to_string().contains("at most 10 pictures"), "{e}");
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!((e.body.text(), e.signature.pictures()), (&text, &held[..]));
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!((sig.body(), sig.pictures()), (&text, &held[..]));
}

#[test]
fn a_new_picture_over_one_selected_when_the_open_signatures_pictures_weigh_as_much_as_they_may_is_refused_and_changes_nothing() {
    use mailcraft_model::signature::{MAX_PICTURE_BYTES, MAX_PICTURES_BYTES};
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    for n in 0..MAX_PICTURES_BYTES / MAX_PICTURE_BYTES {
        run(&mut s, "signature.picture.add", json!({"data": png_of(u8::try_from(n).unwrap(), MAX_PICTURE_BYTES), "file": "photo.png", "at": 0}));
    }
    // It fits only if the one it takes the place of is let go: refused, and nothing changes.
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let (text, held) = (s.signature_edit.as_ref().unwrap().body.text().clone(), s.signature_edit.as_ref().unwrap().signature.pictures().to_vec());
    let e = s.run("signature.picture.add", &json!({"data": png_of(9, MAX_PICTURE_BYTES), "file": "seal.png"})).unwrap_err();
    assert!(e.to_string().contains("KB together"), "{e}");
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!((e.body.text(), e.signature.pictures()), (&text, &held[..]));
}

#[test]
fn a_copy_of_a_picture_hidden_in_what_is_pasted_takes_no_room_in_the_open_signature() {
    let most = mailcraft_model::signature::MAX_PICTURES;
    let mut s = session();
    let id = open_with_logo(&mut s);
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    for _ in 2..most {
        run(&mut s, "compose.select", json!({"from": 0}));
        run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    }
    let html = copied["html"].as_str().unwrap();
    let start = html.find("<img").unwrap();
    let tag = &html[start..start + html[start..].find('>').unwrap() + 1];
    // In a comment and in hidden text it is not pasted, and leaves room for the one shown.
    let pasted = format!("<!--{tag}--><div style=\"display:none\">{tag}</div><div>{tag}</div>");
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"html": pasted, "text": copied["text"]}));
    assert_eq!(open_pictures(&s), vec![id; most]);
}

#[test]
fn a_new_picture_over_the_one_selected_never_takes_the_id_of_one_the_open_signature_held_so_undo_never_shows_it_in_that_ones_place() {
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let add = |s: &mut Session, n: u8, at: Option<usize>| {
        let params = match at {
            Some(at) => json!({"data": png_of(n, 0), "file": "badge.png", "at": at}),
            None => json!({"data": png_of(n, 0), "file": "badge.png"}),
        };
        u32::try_from(run(s, "signature.picture.add", params)["id"].as_u64().unwrap()).unwrap()
    };
    let held = |s: &Session, id: u32| s.signature_edit.as_ref().unwrap().signature.picture(id).map(|p| p.data.as_ref().clone());
    let bytes = |n: u8| mailcraft_charset::base64::STANDARD.decode(png_of(n, 0)).unwrap();
    // Replacing the only picture it holds, then the one with the highest id (beside the first).
    let replace = |s: &mut Session, at: usize, n: u8| {
        let old = open_pictures(s)[at];
        let was = held(s, old);
        assert!(was.is_some());
        run(s, "compose.select", json!({"from": at, "to": at + 1}));
        let new = add(s, n, None);
        assert_ne!(new, old, "a new id");
        assert_eq!(open_pictures(s)[at], new);
        // Undone, the one it replaced is back in the text, as it was (not the new one by another
        // name, nor a picture it no longer holds).
        run(s, "compose.undo", json!({}));
        assert_eq!((open_pictures(s)[at], held(s, old)), (old, was));
        run(s, "compose.redo", json!({}));
        assert_eq!((open_pictures(s)[at], held(s, new)), (new, Some(bytes(n))));
    };
    add(&mut s, 1, Some(0));
    replace(&mut s, 0, 3);
    add(&mut s, 2, Some(1));
    replace(&mut s, 1, 4);
    // One deleted from the text, then a new one: the new one has an id of its own too.
    let last = *open_pictures(&s).iter().max().unwrap();
    let place = super::signature::picture_places(s.signature_edit.as_ref().unwrap().body.text(), last)[0];
    run(&mut s, "edit.cut", json!({"from": place, "to": place + 1}));
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    assert_ne!(add(&mut s, 9, Some(end)), last);
}

#[test]
fn a_picture_of_the_open_signature_one_or_two_pixels_wide_is_cut_and_pasted_back() {
    // Made so, or kept so in the file it was read from.
    let stored = json!({"name": "Dot", "body": {"paragraphs": [{"runs": [{"text": mailcraft_model::rich::OBJECT.to_string(), "picture": 1}]}]},
        "pictures": [{"id": 1, "name": "dot.png", "data": png(), "width": 1, "alt": "Dot"}]});
    for width in [Some(1), Some(2), None] {
        let mut s = session();
        let id = match width {
            Some(width) => {
                let id = open_with_logo(&mut s);
                run(&mut s, "signature.picture.set", json!({"id": id, "width": width}));
                id
            }
            None => {
                keep_stored(&mut s, stored.clone());
                run(&mut s, "signature.open", json!({"name": "Dot"}));
                1
            }
        };
        let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
        assert!(open_pictures(&s).is_empty());
        let out = run(&mut s, "edit.paste", json!({"html": cut["html"], "text": cut["text"]}));
        assert!(out.get("note").is_none(), "width {width:?}: {out} {cut}");
        assert_eq!(open_pictures(&s), [id], "width {width:?}: {cut}");
    }
}

/// `json` read as a signature file holds it, and kept in the mailbox.
fn keep_stored(s: &mut Session, json: Value) {
    s.mailbox.signatures.push(serde_json::from_value(json).unwrap());
}

#[test]
fn a_stored_signature_whose_picture_has_the_last_id_there_is_refuses_a_new_picture_rather_than_give_it_that_id_again() {
    let mut s = session();
    let object = mailcraft_model::rich::OBJECT.to_string();
    keep_stored(
        &mut s,
        json!({"name": "Last", "body": {"paragraphs": [{"runs": [{"text": object, "picture": u32::MAX}, {"text": "Avery"}]}]},
            "pictures": [{"id": u32::MAX, "name": "logo.png", "data": png_of(1, 0), "alt": "Logo"}]}),
    );
    let bytes = |n: u8| mailcraft_charset::base64::STANDARD.decode(png_of(n, 0)).unwrap();
    let held = |s: &Session| s.signature_edit.as_ref().unwrap().signature.picture(u32::MAX).map(|p| p.data.as_ref().clone());
    run(&mut s, "signature.open", json!({"name": "Last"}));
    assert_eq!(open_pictures(&s), [u32::MAX]);
    // Over it, a new picture is refused, and changes nothing.
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    let before = s.signature_edit.as_ref().unwrap().body.text().clone();
    let e = s.run("signature.picture.add", &json!({"data": png_of(2, 0), "file": "badge.png"})).unwrap_err();
    assert!(e.to_string().contains("can't take another picture"), "{e}");
    assert_eq!((s.signature_edit.as_ref().unwrap().body.text(), held(&s)), (&before, Some(bytes(1))));
    // Deleted first, so is one put where it was: undo brings back the one it held, as it was.
    run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    let e = s.run("signature.picture.add", &json!({"data": png_of(2, 0), "file": "badge.png", "at": 0})).unwrap_err();
    assert!(e.to_string().contains("can't take another picture"), "{e}");
    run(&mut s, "compose.undo", json!({}));
    assert_eq!((open_pictures(&s), held(&s)), (vec![u32::MAX], Some(bytes(1))));
    // Closed, it refuses one too, rather than hold two pictures of that id.
    run(&mut s, "signature.close", json!({"discard": true}));
    let e = s.run("signature.picture.add", &json!({"name": "Last", "data": png_of(2, 0), "file": "badge.png", "at": 0})).unwrap_err();
    assert!(e.to_string().contains("can't take another picture"), "{e}");
    let sig = s.mailbox.signature("Last").unwrap();
    assert_eq!((sig.pictures().len(), sig.body().pictures()), (1, vec![u32::MAX]));
}

#[test]
fn the_open_signature_says_pictures_were_left_out_only_when_the_reader_shows_one_it_left_out() {
    let mut s = session();
    open_with_logo(&mut s);
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    // `<img` in an attribute, in a comment or as part of another name is no picture.
    for html in ["<div title=\"<img\">hello</div>", "<!-- <img -->hello", "<imgx>hello"] {
        let out = run(&mut s, "edit.paste", json!({"html": html}));
        assert!(out.get("note").is_none(), "{html}: {out}");
    }
    // A picture it does not hold and one of the web are. (One written into the HTML is kept as a
    // picture of the signature, #2275.)
    for html in ["hello<img src=\"cid:other@x\">", "hello<img src=\"https://example.org/a.png\">"] {
        let out = run(&mut s, "edit.paste", json!({"html": html}));
        assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{html}: {out}");
    }
}

#[test]
fn the_open_signature_says_nothing_of_a_picture_past_the_most_blocks_the_reading_pane_shows() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let own = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}))["html"].as_str().unwrap().to_string();
    let held = own.split("cid:").nth(1).and_then(|rest| rest.split('"').next()).unwrap().to_string();
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    // The reading pane gives the line three blocks and each rule one, and stops at the most it
    // gives: the picture of the web after them is never shown, so nothing shown was left out.
    let rules = "<hr>".repeat(mailcraft_html::MAX_BLOCKS - 3);
    let html = format!("<div>a<img src=\"cid:{held}\">b</div>{rules}<img src=\"https://example.org/a.png\">");
    let out = run(&mut s, "edit.paste", json!({"html": html}));
    assert!(out.get("note").is_none(), "{out}");
    assert_eq!(open_pictures(&s), [id, id]);
}

#[test]
fn the_open_signature_says_a_picture_was_left_out_when_the_paste_is_nothing_else() {
    for params in [json!({"html": "<img src=\"https://example.org/a.png\">"}), json!({"html": "<img src=\"https://example.org/a.png\">", "text": ""})]
    {
        let mut s = session();
        open_with_logo(&mut s);
        let end = s.signature_edit.as_ref().unwrap().body.text().len();
        run(&mut s, "compose.select", json!({"from": end}));
        let before = s.signature_edit.as_ref().unwrap().body.clone();
        let out = run(&mut s, "edit.paste", params.clone());
        assert!(out["note"].as_str().is_some_and(|n| n.contains("left out")), "{params}: {out}");
        let after = &s.signature_edit.as_ref().unwrap().body;
        assert_eq!((after.text(), after.selection()), (before.text(), before.selection()), "{params}");
    }
}

/// A paste into the open signature that reaches the most paragraphs a text holds, its picture
/// past them, is far longer than a signature may be: refused, and nothing changes, rather than
/// the text going in without the picture.
#[test]
fn a_paste_into_the_open_signature_past_the_most_paragraphs_a_text_holds_is_refused_for_its_length() {
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": 0, "to": end}));
    let text = s.signature_edit.as_ref().unwrap().body.text().clone();
    let html = format!("<pre>{}</pre><img src=\"https://example.org/chart.png\">", "x\n".repeat(50_000));
    let e = s.run("edit.paste", &json!({"html": html})).unwrap_err();
    assert!(e.to_string().contains("characters"), "{e}");
    assert_eq!(s.signature_edit.as_ref().unwrap().body.text(), &text);
}

/// A message whose signature, read from its file, has a picture of the id the message's first
/// picture gets: the message, written in HTML with that picture in "Hello world", and where the
/// signature's picture and the signature start.
fn with_a_signature_picture_of_the_messages_id(s: &mut Session) -> (u32, usize, usize) {
    let id = mailcraft_model::pictures::FIRST_ID;
    let object = mailcraft_model::rich::OBJECT.to_string();
    keep_stored(
        s,
        json!({"name": "Overlap", "body": {"paragraphs": [{"runs": [{"text": "Avery "}, {"text": object, "picture": id}]}]},
            "pictures": [{"id": id, "name": "logo.png", "data": png_of(1, 0), "alt": "Logo"}]}),
    );
    let a = account(s);
    run(s, "signature.defaults", json!({"account": a, "new": "Overlap"}));
    run(s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello world"}));
    run(s, "compose.formatHtml", json!({}));
    let added = run(s, "insert.picture", json!({"data": png_of(2, 0), "file": "chart.png", "alt": "Chart", "at": 5}))["id"].as_u64();
    assert_eq!(added, Some(u64::from(id)));
    let text = s.compose.as_ref().unwrap().body.text().clone();
    let objects: Vec<usize> = text.text().chars().enumerate().filter(|(_, c)| *c == mailcraft_model::rich::OBJECT).map(|(i, _)| i).collect();
    assert_eq!(objects.len(), 2, "{}", text.text());
    (id, objects[1], text.signature_start().unwrap())
}

#[test]
fn a_copy_of_the_signatures_picture_in_a_message_names_none_of_the_messages_pictures() {
    let mut s = session();
    let (_, logo, start) = with_a_signature_picture_of_the_messages_id(&mut s);
    // Alone, and with the signature's text around it: as before, it is not taken along.
    for (from, to) in [(logo, logo + 1), (start, logo + 1)] {
        let copied = run(&mut s, "edit.copy", json!({"from": from, "to": to}));
        let (html, text) = (copied["html"].as_str().unwrap(), copied["text"].as_str().unwrap());
        assert!(!html.contains("<img") && !text.contains("Chart"), "{from}..{to}: {copied}");
    }
    // Its plain text, which is also what the primary selection is given, says nothing of it.
    let part = s.compose.as_ref().unwrap().body.text().slice(start, logo + 1).unwrap();
    assert_eq!(super::format::plain_text(&s, &part), "Avery ");
    // The message's own picture of that id is still copied as itself.
    let copied = run(&mut s, "edit.copy", json!({"from": 5, "to": 6}));
    assert_eq!(copied["text"], "[Chart]");
}

#[test]
fn the_signatures_picture_in_a_message_takes_none_of_the_room_of_the_messages_pictures() {
    let mut s = session();
    with_a_signature_picture_of_the_messages_id(&mut s);
    let most = mailcraft_model::pictures::MAX_PICTURES;
    for n in 2..most {
        run(&mut s, "insert.picture", json!({"data": png_of(u8::try_from(n + 2).unwrap(), 0), "file": "chart.png", "at": 0}));
    }
    // Twenty-nine of the message's, and the signature's: the thirtieth of the message's goes in.
    run(&mut s, "insert.picture", json!({"data": png_of(200, 0), "file": "chart.png", "at": 0}));
    assert_eq!(s.compose.as_ref().unwrap().pictures.len(), most);
}

#[test]
fn a_picture_the_open_signature_replaced_is_brought_back_by_undo_and_kept_by_a_save() {
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let bytes = |n: u8| mailcraft_charset::base64::STANDARD.decode(png_of(n, 0)).unwrap();
    let old = run(&mut s, "signature.picture.add", json!({"data": png_of(1, 0), "file": "a.png", "at": 0}))["id"].as_u64().unwrap();
    let old = u32::try_from(old).unwrap();
    run(&mut s, "compose.select", json!({"from": 0, "to": 1}));
    run(&mut s, "signature.picture.add", json!({"data": png_of(2, 0), "file": "b.png"}));
    run(&mut s, "compose.undo", json!({}));
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!((sig.body().pictures(), sig.picture(old).map(|p| p.data.as_ref().clone())), (vec![old], Some(bytes(1))));
    // Opened again, it is there.
    run(&mut s, "signature.close", json!({}));
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    assert_eq!(open_pictures(&s), [old]);
}

#[test]
fn a_signature_an_earlier_version_named_is_found_by_that_name() {
    // An earlier version kept a name with two spaces (#454): set by it, it is that one, changed.
    let mut s = session();
    run(&mut s, "signature.set", json!({"name": "Old name", "text": "Before"}));
    let at = s.mailbox.signatures.iter().position(|x| x.name == "Old name").unwrap();
    s.mailbox.signatures[at].name = "Old  name".into();
    let count = s.mailbox.signatures.len();
    run(&mut s, "signature.set", json!({"name": "Old  name", "text": "After"}));
    assert_eq!(s.mailbox.signatures.len(), count);
    let kept = s.mailbox.signature("Old  name").unwrap();
    assert_eq!((kept.name.as_str(), kept.plain().as_str()), ("Old  name", "After"));
    // And one it kept under a name of nothing that shows, which a new one can't take.
    s.mailbox.signatures[at].name = "\u{200b}".into();
    run(&mut s, "signature.set", json!({"name": "\u{200b}", "text": "Again"}));
    assert_eq!(s.mailbox.signature("\u{200b}").map(|x| x.plain()), Some("Again".to_string()));
    assert!(s.run("signature.set", &json!({"name": "\u{200c}", "text": "New"})).is_err());
}

/// A picture of the owner's text beside an HTML signature's own picture: a draft reopened takes
/// the first back as the text's and the second as the signature's, each once (#580, #2215).
#[test]
fn a_picture_of_the_text_and_an_html_signature_picture_each_come_back_with_a_draft() {
    let mut s = session();
    run(&mut s, "signature.html", json!({"name": "Standard", "html": format!("<p>Avery Quinn</p><img src=\"data:image/png;base64,{}\">", png())}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    let mut chart = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    chart.resize(chart.len() + 8, 7);
    run(&mut s, "insert.picture", json!({"data": mailcraft_charset::base64::STANDARD.encode(&chart), "file": "chart.png"}));
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    for _ in 0..2 {
        run(&mut s, "compose.close", json!({}));
        run(&mut s, "mail.editDraft", json!({"id": draft}));
        let c = s.compose.as_ref().unwrap();
        assert_eq!(c.pictures.len(), 1);
        assert_eq!(c.pictures[0].data.as_slice(), chart.as_slice());
        assert_eq!(c.body.text().pictures(), vec![c.pictures[0].id]);
        assert_eq!(c.signature.as_ref().unwrap().parts.len(), 1);
        assert!(c.attachments.is_empty(), "{:?}", c.attachments.iter().map(|a| &a.content_id).collect::<Vec<_>>());
        run(&mut s, "compose.saveDraft", json!({}));
        assert_eq!(s.mailbox.message(draft).unwrap().attachments.len(), 2);
    }
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.attachments.len(), 2);
    let html = m.body.html.as_ref().unwrap();
    for a in &m.attachments {
        assert!(html.contains(&format!("src=\"cid:{}\"", a.content_id)), "{} not in {html}", a.content_id);
    }
    assert_ne!(m.attachments[0].content_id, m.attachments[1].content_id);
}

#[test]
fn reopening_a_signed_reply_draft_keeps_the_quote_separate_when_signature_recovery_fails() {
    use super::compose::QUOTE_MARK;

    for case in ["valid", "cross-boundary styles", "limit after quote", "limit before quote", "too many media environments"] {
        let mut s = session();
        let account = account(&s);
        run(&mut s, "signature.set", json!({"name": "Styled", "text": ""}));
        run(&mut s, "signature.html", json!({"name": "Styled", "html": "<p>Visible sign-off</p><blockquote>Hidden template text</blockquote>"}));
        run(&mut s, "signature.defaults", json!({"account": account, "reply": "Styled"}));
        let inbox = s.mailbox.folder_of_kind(account, mailcraft_model::FolderKind::Inbox).unwrap();
        let original = s
            .mailbox
            .add_message(mailcraft_model::Message {
                account,
                folder: inbox,
                from: mailcraft_model::Address::new("Kit", "kit@example.org"),
                subject: "Original".into(),
                body: mailcraft_model::Body { text: "Original words".into(), html: Some("<p>Original words</p>".into()) },
                ..Default::default()
            })
            .unwrap();
        run(&mut s, "mail.reply", json!({"id": original}));
        run(&mut s, "compose.type", json!({"text": "My reply"}));
        let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
        run(&mut s, "compose.close", json!({}));
        let html = s.mailbox.message_mut(draft).unwrap().body.html.as_mut().unwrap();
        assert!(html.contains(QUOTE_MARK) && html.contains("mailcraft-signature"), "{html}");
        if matches!(case, "cross-boundary styles" | "limit after quote") {
            *html = html.replacen(
                "My reply",
                r#"<span class="authored" style="font-weight:normal;font-style:italic"><a href="sms:+12025550123">My reply</a></span> <a href="ftp://files.example.org/report">Report</a>"#,
                1,
            );
            *html = html.replacen("</head>", "<style>.authored {font-weight:bold!important}</style></head>", 1);
            *html = html.replacen("Original words", r#"<a href="sms:+12025550123">Original words</a>"#, 1);
        }
        if case == "cross-boundary styles" {
            *html = html.replacen(
                "<!--mailcraft-signature-->",
                r#"<table data-mailcraft-grid="1"><tr><td>Draft cell</td></tr></table><!--mailcraft-signature-->"#,
                1,
            );
            *html = html.replacen(QUOTE_MARK, &format!("{QUOTE_MARK}<style>blockquote {{display:none}}</style>"), 1);
            *html = html.replacen("</head>", "<style>.not-carried {display:none}</style></head>", 1);
            *html = html.replacen("Original words", "<span class='not-carried'>Hidden quote text</span>Original words", 1);
        } else if case == "limit after quote" {
            let padding = " ".repeat(mailcraft_html::MAX_INPUT + 1);
            *html = html.replacen("</body>", &format!("{padding}</body>"), 1);
            assert!(html.len() > mailcraft_html::MAX_INPUT);
        } else if case == "limit before quote" {
            // Escaped characters can exceed the parser's byte limit before the quote.
            let body = "&amp;".repeat(mailcraft_html::MAX_INPUT / "&amp;".len() + 32);
            *html = html.replacen("My reply", &body, 1);
            assert!(html.find(QUOTE_MARK).unwrap() > mailcraft_html::MAX_INPUT);
        } else if case == "too many media environments" {
            let widths: String = (1..=8).map(|step| format!("@media (min-width:{}px) {{ .example {{ color: red }} }}", step * 100)).collect();
            let style = format!("<style>{widths}@media (prefers-color-scheme:dark) {{ .example {{ color: white }} }}</style>");
            *html = html.replacen("</head>", &format!("{style}</head>"), 1);
            assert!(!mailcraft_html::media_envs(&mailcraft_html::media_lists(html)).1);
        }

        if matches!(case, "limit before quote" | "too many media environments") {
            let saved = s.mailbox.message(draft).unwrap().body.clone();
            let error = s.run("mail.editDraft", &json!({"id": draft})).unwrap_err().to_string();
            assert!(error.contains("this draft's HTML can't be read safely enough to edit it"), "{case}: {error}");
            assert!(s.compose.is_none(), "{case}");
            assert!(s.run("compose.saveDraft", &json!({})).is_err(), "{case}");
            assert_eq!(s.mailbox.message(draft).unwrap().body, saved, "{case}");
            continue;
        }

        run(&mut s, "mail.editDraft", json!({"id": draft}));
        let c = s.compose.as_ref().unwrap();
        let shown = c.body.plain();
        assert!(shown.contains("My reply") && shown.contains("Visible sign-off"), "{case}: {shown}");
        assert!(!shown.contains("Original words"), "{case}: {shown}");
        assert_eq!(c.signature_html_shown().is_some(), case == "valid", "{case}");
        let quote = c.quote.as_ref().expect("the original is still a separate quote");
        assert!(quote.text.contains("Original words"), "{case}: {:?}", quote.text);
        let runs = || c.body.text().paragraphs().iter().flat_map(|p| &p.runs);
        if matches!(case, "cross-boundary styles" | "limit after quote") {
            assert!(
                runs().any(|r| r.text == "My reply" && r.style.bold && r.style.italic && r.style.link.as_deref() == Some("sms:+12025550123")),
                "{case}: the stylesheet's important font weight and the inline italic should both survive"
            );
            assert!(runs().any(|r| r.text == "Report" && r.style.link.as_deref() == Some("ftp://files.example.org/report")), "{case}");
            assert!(!quote.html.contains("sms:"), "{case}: {}", quote.html);
        }
        if case == "cross-boundary styles" {
            assert!(runs().any(|r| r.table.is_some()), "the draft's grid remains editable");
            assert!(!shown.contains("Hidden template text"));
            assert!(!quote.text.contains("Hidden quote text"));
            let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
            let sent = &s.mailbox.message(id).unwrap().body;
            for hidden in ["Hidden template text", "Hidden quote text"] {
                assert!(!sent.text.contains(hidden) && !sent.html.as_ref().unwrap().contains(hidden));
            }
        }
    }
}

#[test]
fn reopening_keeps_the_description_of_an_authored_picture_when_signature_recovery_fails() {
    let cid = format!("pic-{}.draft@mailcraft.invalid", mailcraft_model::pictures::FIRST_ID);
    let picture = format!(r#"<p>My reply <img src="cid:{cid}" alt="Status diagram"></p>"#);
    let (mut s, draft) = marked_signature_draft(
        &picture,
        "<p>Visible sign-off</p><blockquote>Hidden template text</blockquote>",
        vec![signature_part(&cid, b"diagram")],
    );
    let html = s.mailbox.message_mut(draft).unwrap().body.html.as_mut().unwrap();
    *html = html
        .replace("</body>", &format!("{}<style>blockquote {{display:none}}</style><p>Original words</p></div></body>", super::compose::QUOTE_MARK));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.signature_html_shown().is_none(), "the reply opened through the fallback");
    assert!(!c.body.plain().contains("Hidden template text"));
    assert_eq!(c.pictures.len(), 1);
    assert_eq!(c.pictures[0].alt, "Status diagram");
    let saved = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    let saved_html = s.mailbox.message(saved).unwrap().body.html.as_deref().unwrap();
    assert!(saved_html.contains(r#"alt="Status diagram""#), "{saved_html}");
    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let message = s.mailbox.message(sent).unwrap();
    assert!(message.body.text.contains("Status diagram"), "{:?}", message.body.text);
}

#[test]
fn reopening_does_not_restore_signature_text_hidden_in_the_default_environment() {
    let (mut s, draft) = marked_signature_draft(
        "<p>My reply</p>",
        "<style>@media (prefers-color-scheme: dark) { .internal { display:none } }</style>\
         <p>Visible sign-off</p><p class=internal>Internal template text</p>",
        Vec::new(),
    );
    let html = s.mailbox.message_mut(draft).unwrap().body.html.as_mut().unwrap();
    *html = html
        .replace("<html>", "<html><head><style>.internal { display:none }</style></head>")
        .replace("</body>", &format!("{}<p>Original words</p></div></body>", super::compose::QUOTE_MARK));

    run(&mut s, "mail.editDraft", json!({"id": draft}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.signature_html_shown().is_none(), "the isolated signature is unsafe to restore");
    assert!(c.body.plain().contains("Visible sign-off"));
    assert!(!c.body.plain().contains("Internal template text"));
    assert!(c.quote.as_ref().unwrap().text.contains("Original words"));

    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let body = &s.mailbox.message(sent).unwrap().body;
    assert!(body.text.contains("Visible sign-off"));
    assert!(!body.text.contains("Internal template text"));
    assert!(!body.html.as_deref().unwrap().contains("Internal template text"));
}

#[test]
fn an_expanded_draft_prefix_that_would_be_truncated_leaves_the_saved_draft_intact() {
    let own = format!("<p>{}Last words of the draft</p>", "<span class=authored>word </span>".repeat(12_000));
    let (mut s, draft) = marked_signature_draft(&own, "<p>Visible sign-off</p><blockquote>Internal template text</blockquote>", Vec::new());
    let html = s.mailbox.message_mut(draft).unwrap().body.html.as_mut().unwrap();
    let style = format!("<style>.authored {{font-family: \"{}\"}}</style>", "x".repeat(200));
    *html = html
        .replace("<html>", &format!("<html><head>{style}</head>"))
        .replace("</body>", &format!("{}<style>blockquote {{display:none}}</style><p>Original words</p></div></body>", super::compose::QUOTE_MARK));
    assert!(html.len() < mailcraft_html::MAX_INPUT, "the stored HTML fits the read limit");
    let saved = s.mailbox.message(draft).unwrap().body.clone();

    let error = s.run("mail.editDraft", &json!({"id": draft})).unwrap_err().to_string();
    assert!(error.contains("this draft's HTML can't be read safely enough to edit it"), "{error}");
    assert!(s.compose.is_none());
    assert!(s.run("compose.saveDraft", &json!({})).is_err());
    assert_eq!(s.mailbox.message(draft).unwrap().body, saved);
}

/// A picture cut from the open signature, then Insert Picture there, then the cut pasted back:
/// the cut picture is still held, so the paste brings it back, and both are saved.
#[test]
fn a_cut_picture_of_the_open_signature_is_pasted_back_after_insert_picture_adds_another() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let logo = s.signature_edit.as_ref().unwrap().signature.picture(id).map(|p| p.data.to_vec()).unwrap();
    let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let added = run(&mut s, "signature.picture.add", json!({"data": png_of(7, 0), "file": "badge.png"}));
    let badge = u32::try_from(added["id"].as_u64().unwrap()).unwrap();
    let end = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": end}));
    let out = run(&mut s, "edit.paste", json!({"html": cut["html"], "text": cut["text"]}));
    assert!(out.get("note").is_none(), "nothing was left out: {out}");
    assert_eq!(open_pictures(&s), [badge, id]);
    run(&mut s, "signature.save", json!({}));
    let sig = s.mailbox.signature("Standard").unwrap();
    assert_eq!(sig.picture(id).map(|p| p.data.to_vec()), Some(logo), "the cut picture is kept");
    assert_eq!(sig.pictures().len(), 2);
}

/// Insert Picture in the open signature reports the weight of the pictures it sends: not those
/// it keeps beside them, cut from its text.
#[test]
fn insert_picture_in_the_open_signature_weighs_only_the_pictures_its_text_shows() {
    use mailcraft_model::signature::MAX_PICTURE_BYTES;
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    run(&mut s, "signature.picture.add", json!({"data": png_of(1, MAX_PICTURE_BYTES), "file": "photo.png", "at": 0}));
    run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    let added = run(&mut s, "signature.picture.add", json!({"data": png_of(2, 100), "file": "badge.png", "at": 0}));
    assert_eq!(added["bytes"], 100, "{added}");
}

/// The open signature never grows past the most characters a signature holds, so that it can
/// always be saved: a paste of a picture or of text, or typing, past it is refused and changes
/// nothing; a picture over one selected character at the most still goes in.
#[test]
fn an_edit_that_would_make_the_open_signature_longer_than_a_signature_holds_is_refused() {
    let most = mailcraft_model::signature::MAX_TEXT;
    let mut s = session();
    open_with_logo(&mut s);
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    let len = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": len}));
    run(&mut s, "edit.paste", json!({"text": "x".repeat(most - len)}));
    assert_eq!(s.signature_edit.as_ref().unwrap().body.text().len(), most);
    let (text, held) = (s.signature_edit.as_ref().unwrap().body.text().clone(), s.signature_edit.as_ref().unwrap().signature.pictures().to_vec());
    for (id, params) in [
        ("edit.paste", json!({"html": copied["html"], "text": copied["text"]})),
        ("edit.paste", json!({"text": "y"})),
        ("compose.type", json!({"text": "y"})),
    ] {
        let e = s.run(id, &params).unwrap_err();
        assert!(e.to_string().contains("characters"), "{id}: {e}");
        let e = s.signature_edit.as_ref().unwrap();
        assert_eq!((e.body.text(), e.signature.pictures()), (&text, &held[..]), "{id}");
    }
    run(&mut s, "compose.select", json!({"from": most - 1, "to": most}));
    run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    assert_eq!(open_pictures(&s).len(), 2);
    run(&mut s, "signature.save", json!({}));
    assert_eq!(s.mailbox.signature("Standard").unwrap().body().len(), most);
}

/// The message's picture cut, its id that of the signature's picture: a new picture, inserted or
/// pasted, that needs its room lets go of it, as of any picture cut. The signature's picture, whose
/// id is the signature's own, doesn't hold it.
#[test]
fn a_cut_picture_of_the_message_with_the_id_of_the_signatures_picture_makes_room_for_a_new_one() {
    let most = mailcraft_model::pictures::MAX_PICTURES;
    for paste in [false, true] {
        let mut s = session();
        with_a_signature_picture_of_the_messages_id(&mut s);
        run(&mut s, "edit.cut", json!({"from": 5, "to": 6}));
        for n in 1..most {
            run(&mut s, "insert.picture", json!({"data": png_of(u8::try_from(10 + n).unwrap(), 0), "file": "badge.png", "at": 0}));
        }
        let last = png_of(99, 0);
        if paste {
            run(&mut s, "compose.select", json!({"from": 0}));
            run(&mut s, "edit.paste", json!({"html": format!("<img src=\"data:image/png;base64,{last}\" alt=\"Seal\">"), "text": "[Seal]"}));
        } else {
            run(&mut s, "insert.picture", json!({"data": last, "file": "seal.png", "at": 0}));
        }
        let shown = super::format::message_shows(s.compose.as_ref().unwrap().body.text());
        assert_eq!(shown.len(), most, "paste {paste}");
    }
}

/// The message's picture cut, its id that of the signature's picture: what is sent holds the
/// signature's picture only, never the cut one's bytes.
#[test]
fn a_cut_picture_of_the_message_with_the_id_of_the_signatures_picture_is_not_sent() {
    let mut s = session();
    with_a_signature_picture_of_the_messages_id(&mut s);
    run(&mut s, "edit.cut", json!({"from": 5, "to": 6}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap().clone();
    let chart = mailcraft_charset::base64::STANDARD.decode(png_of(2, 0)).unwrap();
    let sent: Vec<&str> = m.attachments.iter().map(|a| a.content_id.as_str()).collect();
    assert!(m.attachments.iter().all(|a| *a.data != chart), "the cut chart is not sent: {sent:?}");
    assert!(sent.iter().any(|cid| cid.starts_with("sig-")), "the logo is: {sent:?}");
}

/// Insert Picture at the end of the open signature as long as a signature may be is refused, and
/// changes nothing, as any edit past that is.
#[test]
fn insert_picture_at_the_end_of_an_open_signature_as_long_as_it_may_be_is_refused() {
    let most = mailcraft_model::signature::MAX_TEXT;
    let mut s = session();
    run(&mut s, "signature.open", json!({"name": "Standard"}));
    let len = s.signature_edit.as_ref().unwrap().body.text().len();
    run(&mut s, "compose.select", json!({"from": len}));
    run(&mut s, "edit.paste", json!({"text": "x".repeat(most - len)}));
    let text = s.signature_edit.as_ref().unwrap().body.text().clone();
    let e = s.run("signature.picture.add", &json!({"data": png_of(1, 0), "file": "badge.png"})).unwrap_err();
    assert!(e.to_string().contains("characters"), "{e}");
    let e = s.signature_edit.as_ref().unwrap();
    assert_eq!((e.body.text(), e.signature.pictures().len()), (&text, 0));
    // Over the last character, it goes in.
    run(&mut s, "compose.select", json!({"from": most - 1, "to": most}));
    run(&mut s, "signature.picture.add", json!({"data": png_of(1, 0), "file": "badge.png"}));
    run(&mut s, "signature.save", json!({}));
}

/// A message showing a picture as often as it may, and a signature with a logo of its own: the
/// draft opens again with every one of them where it stood, and so does a draft of that.
#[test]
fn a_draft_showing_as_many_pictures_as_it_may_opens_again_with_its_signatures_logo_too() {
    let most = mailcraft_model::pictures::MAX_PICTURES;
    let mut s = session();
    let _ = open_with_logo(&mut s);
    run(&mut s, "signature.save", json!({}));
    run(&mut s, "signature.close", json!({}));
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example", "body": "Hello"}));
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "insert.picture", json!({"data": png_of(2, 0), "file": "chart.png", "at": 5}));
    let one = run(&mut s, "edit.copy", json!({"from": 5, "to": 6}));
    for _ in 1..most {
        run(&mut s, "compose.select", json!({"from": 5}));
        run(&mut s, "edit.paste", json!({"html": one["html"], "text": one["text"]}));
    }
    for round in 0..2 {
        let shown = s.compose.as_ref().unwrap().body.text().pictures().len();
        assert_eq!(shown, most + 1, "round {round}");
        run(&mut s, "compose.saveDraft", json!({}));
        let draft = s.compose.as_ref().unwrap().draft.expect("saved");
        run(&mut s, "compose.close", json!({}));
        run(&mut s, "mail.editDraft", json!({"id": draft}));
    }
    assert_eq!(s.compose.as_ref().unwrap().body.text().pictures().len(), most + 1);
}

/// Cut and saved, which lets go of it, the open signature's only logo is still pasted back.
#[test]
fn a_logo_cut_from_a_signature_is_pasted_back_after_it_is_saved() {
    let mut s = session();
    let _ = open_with_logo(&mut s);
    run(&mut s, "signature.save", json!({}));
    let cut = run(&mut s, "edit.cut", json!({"from": 0, "to": 1}));
    run(&mut s, "signature.save", json!({}));
    assert!(s.signature_edit.as_ref().unwrap().signature.pictures().is_empty());
    run(&mut s, "edit.paste", json!({"html": cut["html"], "text": cut["text"]}));
    let shown = open_pictures(&s);
    assert_eq!(shown.len(), 1);
    assert_eq!(s.signature_edit.as_ref().unwrap().signature.picture(shown[0]).unwrap().alt, "Lumen Studio logo");
}

/// Another mailbox opens with no signature of the old one still being edited.
#[test]
fn another_mailbox_closes_the_open_signature_and_forgets_the_last_copy() {
    let mut s = session();
    let _ = open_with_logo(&mut s);
    run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    assert_eq!(s.copied.pictures.len(), 1);
    run(&mut s, "file.new", json!({"discard": true}));
    assert!(s.signature_edit.is_none() && s.copied.pictures.is_empty());
}

/// A logo copied in the open signature is still its own once the signature is renamed: pasted, it
/// is shown again as the signature has it now.
#[test]
fn a_logo_copied_before_the_open_signature_is_renamed_is_still_its_own() {
    let mut s = session();
    let id = open_with_logo(&mut s);
    let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": 1}));
    run(&mut s, "signature.picture.set", json!({"id": id, "alt": "Lumen logo"}));
    run(&mut s, "signature.rename", json!({"name": "Standard", "to": "Work"}));
    run(&mut s, "compose.select", json!({"from": 1}));
    run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
    assert_eq!(open_pictures(&s), [id, id]);
}
