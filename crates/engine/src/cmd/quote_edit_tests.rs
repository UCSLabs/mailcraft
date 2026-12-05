// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Edit Original and Remove Original (#1006): the original a reply or forward in HTML carries
//! becomes text of the message, to be cut, copied and deleted in part as any other, or goes
//! whole; one step of the message's undo puts it back as it was carried.

use mailcraft_model::{Address, Attachment, Id, Message};
use serde_json::json;

use super::compose::QUOTE_MARK;
use super::quote_tests::{compose, run, session};
use crate::Session;

const THREAD: &str = "<html><body><p>Latest <b>news</b> first</p><img src=\"cid:logo@thread.example\" alt=\"logo\">\
<p>Older part of the thread</p><p>Oldest part with <a href=\"https://shop.example/\">a link</a></p></body></html>";

/// A message in HTML with a picture of its own in its text and a file beside it.
fn thread(s: &mut Session, html: &str, more: Vec<Attachment>) -> Id {
    let inbox = s.mailbox.inbox().unwrap();
    let account = s.mailbox.accounts[0].id;
    let logo = Attachment {
        content_id: "logo@thread.example".into(),
        inline: true,
        ..Attachment::new("logo.png", "image/png", b"\x89PNG\r\n\x1a\n".to_vec())
    };
    let notes = Attachment::new("notes.pdf", "application/pdf", vec![1, 2, 3]);
    let mut attachments = vec![logo, notes];
    attachments.extend(more);
    let m = Message {
        account,
        folder: inbox,
        message_id: "thread.1@thread.example".into(),
        from: Address::new("Rowan Vale", "rowan@thread.example"),
        to: vec![Address::new("Avery Quinn", "avery@lumen.example")],
        subject: "Thread".into(),
        date: 1_791_000_000,
        body: mailcraft_model::Body {
            text: "Latest news first\n\nOlder part of the thread\n\nOldest part with a link".into(),
            html: Some(html.into()),
        },
        attachments,
        ..Default::default()
    };
    s.mailbox.add_message(m).unwrap()
}

/// Where `words` start and end in the text of the message being written, in characters.
fn span(s: &Session, words: &str) -> (usize, usize) {
    let plain = compose(s).body.plain();
    let at = plain.find(words).unwrap_or_else(|| panic!("{words}: {plain}"));
    let from = plain[..at].chars().count();
    (from, from + words.chars().count())
}

fn names(attachments: &[Attachment]) -> Vec<&str> {
    let mut names: Vec<&str> = attachments.iter().map(|a| a.name.as_str()).collect();
    names.sort_unstable();
    names
}

#[test]
fn a_reply_s_original_is_edited_as_text_and_part_of_it_deleted() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    let signature = compose(&s).body.text().signature();
    assert!(compose(&s).quote.is_some() && !compose(&s).body.plain().contains("Older part"));
    assert!(s.enabled("compose.editQuote") && s.enabled("compose.removeQuote"));

    run(&mut s, "compose.editQuote", json!({}));
    let c = compose(&s);
    assert!(c.quote.is_none());
    let plain = c.body.plain();
    for words in ["From:", "Rowan Vale", "Subject: Thread", "Latest news first", "Older part of the thread", "Oldest part with a link"] {
        assert!(plain.contains(words), "{words}: {plain}");
    }
    assert_eq!(c.body.text().signature(), signature, "none of the original joins the signature");
    assert_eq!(c.body.text().pictures().len(), 1, "its picture is a picture of the text");
    assert!(!s.enabled("compose.editQuote") && !s.enabled("compose.removeQuote"));

    let (from, to) = span(&s, "Older part of the thread");
    run(&mut s, "compose.delete", json!({"from": from, "to": to}));
    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(sent).unwrap().clone();
    let html = m.body.html.clone().unwrap();
    assert!(!html.contains(QUOTE_MARK) && !html.contains("Older part") && !m.body.text.contains("Older part"), "{html}");
    assert!(html.contains("Latest") && html.contains("Oldest part") && html.contains("href=\"https://shop.example/\""), "{html}");
    // Its picture still goes, in place, and the original's file doesn't.
    assert_eq!(m.attachments.iter().filter(|a| a.inline).count(), 1, "{:?}", names(&m.attachments));
    assert!(!m.attachments.iter().any(|a| a.name == "notes.pdf"));
}

#[test]
fn undo_puts_the_original_back_as_it_was_carried() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "compose.type", json!({"text": "Thanks"}));
    let before = compose(&s).clone();

    run(&mut s, "compose.editQuote", json!({}));
    let edited = compose(&s).body.plain();
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(compose(&s).quote, before.quote);
    assert_eq!(compose(&s).body.plain(), before.body.plain());
    run(&mut s, "compose.redo", json!({}));
    assert!(compose(&s).quote.is_none());
    assert_eq!(compose(&s).body.plain(), edited);
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(compose(&s).quote, before.quote);
    // The step before it is the owner's typing, as it was.
    run(&mut s, "compose.undo", json!({}));
    assert!(!compose(&s).body.plain().contains("Thanks"));
    assert_eq!(compose(&s).quote, before.quote);
}

#[test]
fn remove_original_takes_it_out_whole_and_undo_brings_it_back() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    let before = compose(&s).clone();

    run(&mut s, "compose.removeQuote", json!({}));
    assert!(compose(&s).quote.is_none());
    assert_eq!(compose(&s).body.plain(), before.body.plain());
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(compose(&s).quote, before.quote);
    run(&mut s, "compose.redo", json!({}));
    assert!(compose(&s).quote.is_none());

    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(sent).unwrap().clone();
    let html = m.body.html.clone().unwrap_or_default();
    assert!(!html.contains(QUOTE_MARK) && !html.contains("Older part") && !m.body.text.contains("Older part"), "{html}");
    assert!(m.attachments.is_empty(), "{:?}", names(&m.attachments));
}

#[test]
fn a_forward_s_pictures_become_the_text_s_and_its_files_stay() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.forward", json!({"id": id}));
    assert_eq!(names(&compose(&s).attachments), ["logo.png", "notes.pdf"]);

    run(&mut s, "compose.editQuote", json!({}));
    assert_eq!(names(&compose(&s).attachments), ["notes.pdf"], "the picture is the text's now, not a file too");
    assert_eq!(compose(&s).body.text().pictures().len(), 1);
    run(&mut s, "compose.undo", json!({}));
    assert!(compose(&s).quote.is_some());
    assert_eq!(names(&compose(&s).attachments), ["logo.png", "notes.pdf"]);
    run(&mut s, "compose.redo", json!({}));
    assert_eq!(names(&compose(&s).attachments), ["notes.pdf"]);

    run(&mut s, "compose.set", json!({"to": "maya@lumen.example"}));
    let sent = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let m = s.mailbox.message(sent).unwrap().clone();
    let pngs = m.attachments.iter().filter(|a| a.data.starts_with(b"\x89PNG")).count();
    assert_eq!(pngs, 1, "the picture goes once: {:?}", names(&m.attachments));
    assert!(m.attachments.iter().any(|a| a.name == "notes.pdf" && !a.inline));
}

#[test]
fn removing_a_forward_s_original_keeps_its_files_but_not_the_pictures_of_its_text() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.forward", json!({"id": id}));
    run(&mut s, "compose.removeQuote", json!({}));
    assert_eq!(names(&compose(&s).attachments), ["notes.pdf"]);
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(names(&compose(&s).attachments), ["logo.png", "notes.pdf"]);
}

#[test]
fn a_draft_keeps_the_original_as_it_was_edited() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    run(&mut s, "compose.editQuote", json!({}));
    let (from, to) = span(&s, "Older part of the thread");
    run(&mut s, "compose.delete", json!({"from": from, "to": to}));
    let d = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "mail.editDraft", json!({"id": d}));
    let c = compose(&s);
    assert!(c.quote.is_none());
    let plain = c.body.plain();
    assert!(plain.contains("Latest news first") && plain.contains("Oldest part") && !plain.contains("Older part"), "{plain}");
    assert_eq!(c.body.text().pictures().len(), 1);
}

#[test]
fn nothing_to_edit_without_an_original_in_html() {
    let mut s = session();
    run(&mut s, "mail.new", json!({}));
    for id in ["compose.editQuote", "compose.removeQuote"] {
        assert!(!s.enabled(id), "{id}");
        assert!(s.run(id, &json!({})).is_err(), "{id}");
    }
    run(&mut s, "compose.close", json!({"discard": true}));
    let id = thread(&mut s, THREAD, Vec::new());
    s.mailbox.message_mut(id).unwrap().body.html = None;
    run(&mut s, "mail.reply", json!({"id": id}));
    assert!(compose(&s).quote.is_none() && compose(&s).body.plain().contains("Older part"), "a plain-text original is text already");
    assert!(s.run("compose.editQuote", &json!({})).is_err());
}

#[test]
fn a_hostile_original_is_edited_without_hanging_or_copying_what_can_t_go() {
    let mut s = session();
    let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
    big.resize(6 * 1024 * 1024, 0);
    let big = Attachment { content_id: "big@thread.example".into(), inline: true, ..Attachment::new("big.png", "image/png", big) };
    let mut html = String::from("<html><body><p>Kept words</p>");
    for _ in 0..3000 {
        html.push_str("<img src=\"cid:missing@thread.example\"><img src=\"cid:big@thread.example\">");
    }
    html.push_str("<img src=\"cid:logo@thread.example\"></body></html>");
    let id = thread(&mut s, &html, vec![big]);
    run(&mut s, "mail.forward", json!({"id": id}));
    let answer = run(&mut s, "compose.editQuote", json!({}));
    let c = compose(&s);
    assert!(c.body.plain().contains("Kept words"));
    // The picture within the caps is kept; the one over them is not copied in, and stays a file.
    assert_eq!(c.pictures.len(), 1, "{:?}", c.pictures.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
    assert!(c.attachments.iter().any(|a| a.name == "big.png"));
    assert!(answer["picturesLeftOut"].as_u64().unwrap_or(0) > 0, "{answer}");
}

/// Opening a reply converts the original into body text without an edit: not dirty, no undo step,
/// and undo does not put the read-only original back. A forward's inline picture becomes a
/// picture of the text; its file stays, and a draft keeps that text without the quote mark.
#[test]
fn opening_edit_quote_puts_the_original_in_text_without_dirtying_or_adding_undo() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    assert!(compose(&s).quote.is_some() && !compose(&s).dirty);

    run(&mut s, "compose.editQuote", json!({"opening": true}));
    let plain = {
        let c = compose(&s);
        assert!(c.quote.is_none());
        assert!(!c.dirty);
        assert_eq!(c.body.undo_len(), 0);
        let plain = c.body.plain();
        for words in ["Latest news first", "Older part of the thread", "Oldest part with a link"] {
            assert!(plain.contains(words), "{words}: {plain}");
        }
        plain
    };
    let _ = s.run("compose.undo", &json!({}));
    assert!(compose(&s).quote.is_none());
    assert!(!compose(&s).dirty);
    assert_eq!(compose(&s).body.undo_len(), 0);
    assert_eq!(compose(&s).body.plain(), plain);

    run(&mut s, "compose.close", json!({"discard": true}));
    run(&mut s, "mail.forward", json!({"id": id}));
    assert_eq!(names(&compose(&s).attachments), ["logo.png", "notes.pdf"]);
    run(&mut s, "compose.editQuote", json!({"opening": true}));
    {
        let c = compose(&s);
        assert!(!c.dirty && c.quote.is_none());
        assert_eq!(c.body.undo_len(), 0);
        assert_eq!(names(&c.attachments), ["notes.pdf"], "the picture is the text's now, not a file too");
        assert_eq!(c.pictures.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["logo.png"]);
    }
    let d = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    let (html, text) = {
        let saved = s.mailbox.message(d).unwrap();
        (saved.body.html.clone().unwrap_or_default(), saved.body.text.clone())
    };
    assert!(!html.contains(QUOTE_MARK), "{html}");
    assert!(text.contains("Latest news first") && text.contains("Older part of the thread"), "{text}");
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "mail.editDraft", json!({"id": d}));
    let c = compose(&s);
    assert!(c.quote.is_none());
    let plain = c.body.plain();
    assert!(plain.contains("Latest news first") && plain.contains("Older part of the thread") && !plain.contains(QUOTE_MARK), "{plain}");
}

/// Once the owner has typed, opening must not fold the original in: that would drop the undo
/// steps already taken. A value that is not true or false is refused too.
#[test]
fn opening_edit_quote_is_refused_once_the_message_was_edited() {
    let mut s = session();
    let id = thread(&mut s, THREAD, Vec::new());
    run(&mut s, "mail.reply", json!({"id": id}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "compose.type", json!({"text": "Thanks"}));
    assert!(compose(&s).dirty && compose(&s).quote.is_some());
    assert!(compose(&s).body.undo_len() > 0);

    assert!(s.run("compose.editQuote", &json!({"opening": true})).is_err());
    assert!(compose(&s).quote.is_some());
    assert!(s.run("compose.editQuote", &json!({"opening": "yes"})).is_err());
    assert!(compose(&s).quote.is_some());
}

/// File › Options › Mail: edit the original in a reply or forward. Off unless the owner turns it on.
#[test]
fn edit_original_option_defaults_off_and_can_be_toggled() {
    let mut s = session();
    let res = run(&mut s, "file.options", json!({}));
    assert_eq!(res["editOriginal"], json!(false));
    let res = run(&mut s, "file.options", json!({"editOriginal": true}));
    assert_eq!(res["editOriginal"], json!(true));
    let res = run(&mut s, "file.options", json!({"editOriginal": false}));
    assert_eq!(res["editOriginal"], json!(false));
}
