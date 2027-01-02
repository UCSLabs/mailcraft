// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where a signature put back by a change of From goes in a reply or forward with its original
//! quoted in the text (#2872). Invented people.

use mailcraft_model::{FolderKind, Id, Mailbox, Message, QuotedAt};
use serde_json::{Value, json};

use crate::{Compose, Session};

const SIG: &str = "Avery Quinn";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn marks(s: &Session) -> usize {
    s.compose.as_ref().unwrap().body.text().paragraphs().iter().filter(|p| p.original).count()
}

fn body(s: &Session) -> String {
    s.compose.as_ref().unwrap().body.plain()
}

/// An account with a signature (in HTML when `html`), one without, and a plain-text message in the
/// first one's Inbox.
fn session(html: bool) -> (Session, Id, Id, Id) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
    let (incoming, outgoing) = (json!({"host": "imap.example.org"}), json!({"host": "smtp.example.org", "port": 587, "security": "starttls"}));
    let mut add = |name: &str| {
        let account = json!({"email": format!("{name}@example.org"), "name": name, "incoming": incoming, "outgoing": outgoing});
        run(&mut s, "account.add", account)["id"].as_u64().unwrap()
    };
    let (a, none) = (add("ada"), add("bo"));
    run(&mut s, "signature.set", json!({"name": "Mine", "text": SIG}));
    if html {
        run(&mut s, "signature.html", json!({"name": "Mine", "html": format!("<p><b>{SIG}</b></p>")}));
    }
    run(&mut s, "signature.defaults", json!({"account": a, "new": "Mine", "reply": "Mine"}));
    run(&mut s, "signature.defaults", json!({"account": none, "new": "", "reply": ""}));
    let inbox = s.mailbox.folder_of_kind(a, FolderKind::Inbox).unwrap();
    let m = s
        .mailbox
        .add_message(Message {
            account: a,
            folder: inbox,
            from: mailcraft_model::Address::new("Kit", "kit@example.org"),
            subject: "Plan".into(),
            body: mailcraft_model::Body { text: "First line\nLast line".into(), html: None },
            ..Default::default()
        })
        .unwrap();
    (s, a, none, m)
}

/// From goes to the account without a signature, then to the one with one.
fn there_and_back(s: &mut Session, a: Id, none: Id) {
    run(s, "compose.set", json!({"account": none, "from": ""}));
    run(s, "compose.set", json!({"account": a, "from": ""}));
}

/// The reply as it stands after `change` was made to its text and its From went to the account
/// without a signature and back.
fn put_back(change: impl Fn(&str) -> String) -> String {
    let (mut s, a, none, m) = session(false);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let text = change(&body(&s));
    run(&mut s, "compose.set", json!({"body": text}));
    run(&mut s, "signature.defaults", json!({"account": a, "reply": "Mine"}));
    there_and_back(&mut s, a, none);
    body(&s)
}

const COPY: &str = "Hi\n\n-----Original Message-----\nFrom: Kit <kit@example.org>\nmy text";

#[test]
fn a_copy_of_the_heading_above_an_untouched_original() {
    let out = put_back(|b| format!("{COPY}{b}"));
    assert!(out.starts_with(&format!("{COPY}\n\n{SIG}\n\n-----Original")), "{out:?}");
}

#[test]
fn a_copy_of_the_heading_above_an_original_edited_further_down() {
    let out = put_back(|b| format!("{COPY}{}", b.replace("Last line", "")));
    assert!(out.starts_with(&format!("{COPY}\n\n{SIG}\n\n-----Original")), "{out:?}");
}

#[test]
fn an_original_with_its_from_line_edited() {
    let out = put_back(|b| format!("Hi{}", b.replace("From: Kit <kit@example.org>", "From: Kit")));
    assert!(out.starts_with(&format!("Hi\n\n{SIG}\n\n-----Original")), "{out:?}");
}

#[test]
fn an_original_whose_heading_is_edited_or_joined_with_the_owners_words() {
    let out = put_back(|b| format!("Hi{}", b.replace("-----Original Message-----", "Kit wrote")));
    assert!(out.starts_with(&format!("Hi\n\n{SIG}\n\nKit wrote\nFrom: ")), "{out:?}");
    // The owner's words now stand on the original's own line.
    let out = put_back(|b| format!("Hi\nBye{}", b.trim_start()));
    assert!(out.starts_with(&format!("Hi\n\n{SIG}\n\nBye-----Original")), "{out:?}");
}

/// Joined and cut apart again, the owner's line above an untouched original is not taken for it.
#[test]
fn a_heading_joined_and_cut_apart_again() {
    let (mut s, a, none, m) = session(false);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let started = body(&s);
    run(&mut s, "compose.type", json!({"text": "Hi"}));
    run(&mut s, "compose.delete", json!({"from": 2, "to": 4}));
    assert!(body(&s).starts_with("Hi-----Original"), "{:?}", body(&s));
    run(&mut s, "compose.select", json!({"from": 2}));
    run(&mut s, "compose.type", json!({"text": "\n"}));
    run(&mut s, "signature.defaults", json!({"account": a, "reply": "Mine"}));
    there_and_back(&mut s, a, none);
    assert_eq!(body(&s), format!("Hi\n\n{SIG}{started}"));
}

/// A copy of the original pasted into another message is the owner's text there.
#[test]
fn a_copied_original_pasted_into_another_message_is_no_original() {
    for format in ["compose.formatPlain", "compose.formatHtml"] {
        let (mut s, a, none, m) = session(false);
        run(&mut s, "mail.reply", json!({"id": m}));
        run(&mut s, format, json!({}));
        assert!(marks(&s) > 3);
        let end = s.compose.as_ref().unwrap().body.text().len();
        let copied = run(&mut s, "edit.copy", json!({"from": 0, "to": end}));
        assert!(!copied.to_string().contains("\"original"), "{copied}");
        run(&mut s, "compose.discard", json!({}));
        run(&mut s, "mail.new", json!({"account": none}));
        run(&mut s, format, json!({}));
        run(&mut s, "edit.paste", json!({"html": copied["html"], "text": copied["text"]}));
        assert!(body(&s).contains("-----Original Message-----") && marks(&s) == 0, "{format}");
        run(&mut s, "compose.set", json!({"account": a, "from": ""}));
        assert!(body(&s).trim_end().ends_with(&format!("Last line\n\n{SIG}")), "{format}: {:?}", body(&s));
    }
}

/// Undo and redo take the marks with the text.
#[test]
fn undo_and_redo_keep_the_place() {
    let (mut s, a, none, m) = session(false);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let (started, marked) = (body(&s), marks(&s));
    run(&mut s, "compose.set", json!({"body": "Gone"}));
    assert_eq!(marks(&s), 0);
    run(&mut s, "compose.undo", json!({}));
    assert_eq!((body(&s), marks(&s)), (started.clone(), marked));
    run(&mut s, "compose.redo", json!({}));
    assert_eq!((body(&s).as_str(), marks(&s)), ("Gone", 0));
    run(&mut s, "compose.undo", json!({}));
    let edited = started.replace("From: Kit <kit@example.org>", "From: Kit");
    run(&mut s, "compose.set", json!({"body": edited}));
    run(&mut s, "signature.defaults", json!({"account": a, "reply": "Mine"}));
    there_and_back(&mut s, a, none);
    assert_eq!(body(&s), format!("\n\n{SIG}{edited}"));
}

/// A message being written without marks (stored before there were any) has its original found by
/// its opening line and the From line under it.
#[test]
fn without_a_mark_the_original_is_found_by_its_text() {
    let (mut s, a, none, m) = session(false);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let started = body(&s);
    let mut old = serde_json::to_value(s.compose.as_ref().unwrap()).unwrap();
    old["body"] = json!(started);
    s.compose = Some(serde_json::from_value::<Compose>(old).unwrap());
    assert_eq!(marks(&s), 0);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": "Mine"}));
    there_and_back(&mut s, a, none);
    assert_eq!(body(&s), format!("\n\n{SIG}{started}"));
}

/// A reply with an HTML signature and `own` words, its original's From line edited, saved as a
/// draft: the session, its two accounts, the draft and its text.
fn draft(format: &str, own: &str) -> (Session, Id, Id, Id, String) {
    let (mut s, a, none, m) = session(true);
    run(&mut s, "mail.reply", json!({"id": m}));
    run(&mut s, format, json!({}));
    run(&mut s, "compose.type", json!({"text": own}));
    let text = body(&s);
    let at = text.find("From: Kit").unwrap() + "From: Kit".len();
    run(&mut s, "compose.delete", json!({"from": at, "to": at + " <kit@example.org>".len()}));
    let text = body(&s);
    let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    (s, a, none, id, text)
}

#[test]
fn a_reopened_draft_knows_where_its_original_starts() {
    for format in ["compose.formatHtml", "compose.formatPlain"] {
        for own in ["", "Hi\nBye", "Hi\u{2028}there\n\nBye"] {
            let (mut s, a, none, id, text) = draft(format, own);
            // Through the mailbox file, and saved and opened a second time.
            let json = serde_json::to_vec(&s.mailbox).unwrap();
            s.mailbox = serde_json::from_slice::<Mailbox>(&json).unwrap();
            for _ in 0..2 {
                run(&mut s, "mail.editDraft", json!({"id": id}));
                assert!(s.compose.as_ref().unwrap().signature.is_some() && marks(&s) > 3, "{format} {own:?}");
                run(&mut s, "compose.saveDraft", json!({}));
                run(&mut s, "compose.close", json!({}));
            }
            run(&mut s, "mail.editDraft", json!({"id": id}));
            there_and_back(&mut s, a, none);
            assert_eq!(body(&s).trim_end(), text.trim_end(), "{format} {own:?}");
        }
    }
}

/// What a mailbox file or a server says of the place is taken only while it fits the text. Else the
/// signature goes at the end, as in a draft that says nothing.
#[test]
fn a_place_that_does_not_fit_the_draft_is_passed_over() {
    let (s, a, none, id, text) = draft("compose.formatHtml", "Hi");
    let kept = s.mailbox.message(id).unwrap().quoted_at.clone().unwrap();
    let ends = |change: &dyn Fn(&mut Message)| {
        let mut s = Session::at(s.mailbox.clone(), 1_800_000_000, 0);
        change(s.mailbox.message_mut(id).unwrap());
        run(&mut s, "mail.editDraft", json!({"id": id}));
        assert_eq!(marks(&s), 0);
        there_and_back(&mut s, a, none);
        assert!(body(&s).trim_end().ends_with(&format!("Last line\n\n{SIG}")), "{:?}", body(&s));
    };
    ends(&|m| m.quoted_at = None);
    for line in [0, 1, kept.line + 1, 10_000, usize::MAX] {
        ends(&|m| m.quoted_at = Some(Box::new(QuotedAt { line, ..*kept })));
    }
    ends(&|m| m.quoted_at = Some(Box::new(QuotedAt { first: 0, ..*kept })));
    // Written in elsewhere, above the original or in its opening line.
    let html = |m: &mut Message, was: &str, now: &str| {
        let changed = m.body.html.take().unwrap().replacen(was, now, 1);
        m.body.html = Some(changed);
    };
    ends(&|m| html(m, "Hi", "Hi</p><p>and more"));
    ends(&|m| html(m, "-----Original Message-----", "Kit wrote"));
    // The file's value isn't one at all: the draft opens all the same.
    let mut file = serde_json::to_value(&s.mailbox).unwrap();
    let mut wrong = 0;
    for bad in [json!("x"), json!(-1), json!(["x"]), json!({"line": -4, "first": "x"}), json!({"line": 1e300}), json!(null)] {
        change_all(&mut file, "quotedAt", &bad, &mut wrong);
        let mailbox = serde_json::from_slice::<Mailbox>(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(mailbox.message(id).unwrap().quoted_at.is_none(), "{bad}");
    }
    assert_eq!(wrong, 6);
    assert!(text.contains(SIG));
}

/// Put `new` in place of every `key` in `v`, counting them.
fn change_all(v: &mut Value, key: &str, new: &Value, count: &mut usize) {
    match v {
        Value::Object(o) => {
            for (k, v) in o.iter_mut() {
                if k == key {
                    *v = new.clone();
                    *count += 1;
                } else {
                    change_all(v, key, new, count);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| change_all(v, key, new, count)),
        _ => {}
    }
}

/// Only a message that can be written again says where its original starts; none that goes out does.
#[test]
fn the_place_stays_on_this_computer() {
    let (mut s, a, none, m) = session(true);
    // One without an original in its text says nothing in the mailbox file.
    run(&mut s, "mail.new", json!({"account": a, "subject": "New", "body": "Hi"}));
    run(&mut s, "compose.saveDraft", json!({}));
    run(&mut s, "compose.close", json!({}));
    assert!(!serde_json::to_string(&s.mailbox).unwrap().contains("quotedAt"));
    // Taken back from the Outbox, it is still known.
    run(&mut s, "sync.waitBeforeSending", json!({"seconds": 10}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let started = body(&s);
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let queued = s.mailbox.message(id).unwrap().clone();
    assert!(queued.quoted_at.is_some());
    let bare = Message { quoted_at: None, ..queued.clone() };
    let wire = |m: &Message| mailcraft_mime_model::write(m, &mailcraft_mime_model::WriteOptions::default());
    assert_eq!(wire(&queued), wire(&bare));
    run(&mut s, "compose.undoSend", json!({}));
    there_and_back(&mut s, a, none);
    assert_eq!(body(&s).trim_end(), started.trim_end());
    // Filed as sent, there is nothing left to write again.
    let mut sent = queued;
    sent.no_longer_draft();
    assert!(sent.quoted_at.is_none());
}

/// An original in HTML made text of the message is marked too, with its header lines or without.
#[test]
fn an_original_in_html_made_text() {
    for headers in [true, false] {
        let (mut s, a, none, m) = session(true);
        s.mailbox.message_mut(m).unwrap().body.html = Some("<p>First line</p><p>Last line</p>".into());
        run(&mut s, "mail.forward", json!({"id": m}));
        if !headers {
            run(&mut s, "compose.removeForwardHeaders", json!({}));
        }
        run(&mut s, "compose.editQuote", json!({}));
        let made = body(&s);
        let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
        there_and_back(&mut s, a, none);
        assert_eq!(body(&s), made, "{headers}");
        run(&mut s, "compose.close", json!({"discard": true}));
        if s.mailbox.message(id).is_some() {
            run(&mut s, "mail.editDraft", json!({"id": id}));
            there_and_back(&mut s, a, none);
            assert_eq!(body(&s).trim_end(), made.trim_end(), "reopened, {headers}");
        }
    }
}

/// A draft saved without a signature and opened again stays without one (#2709).
#[test]
fn a_reopened_draft_saved_without_a_signature_stays_without_one() {
    let (mut s, a, none, m) = session(true);
    run(&mut s, "signature.defaults", json!({"account": a, "reply": ""}));
    run(&mut s, "mail.reply", json!({"id": m}));
    let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "signature.defaults", json!({"account": a, "reply": "Mine"}));
    run(&mut s, "mail.editDraft", json!({"id": id}));
    let was = body(&s);
    there_and_back(&mut s, a, none);
    assert_eq!(body(&s), was);
}

/// A reply with an HTML signature, changed by `edit` while it had none, then saved, closed and opened again
/// when `reopened`: its text once its From went to the account without a signature and back.
fn after(format: &str, reopened: bool, edit: impl Fn(&mut Session)) -> String {
    let (mut s, a, none, m) = session(true);
    run(&mut s, "mail.reply", json!({"id": m}));
    run(&mut s, format, json!({}));
    // (Without the signature, which would stand between the owner's text and the original.)
    run(&mut s, "compose.set", json!({"account": none, "from": ""}));
    edit(&mut s);
    run(&mut s, "compose.set", json!({"account": a, "from": ""}));
    if reopened {
        let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
        run(&mut s, "compose.close", json!({}));
        run(&mut s, "mail.editDraft", json!({"id": id}));
    }
    there_and_back(&mut s, a, none);
    body(&s)
}

const HEADING: &str = "-----Original Message-----";

fn at(s: &Session, what: &str) -> usize {
    let text = body(s);
    text[..text.find(what).unwrap()].chars().count()
}

/// Its text with nothing after its last word and no blank line said twice.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// `edit`, whether the draft was closed in between or not: the signature stands before `below`.
fn the_same_reopened(below: Option<&str>, edit: impl Fn(&mut Session)) {
    for format in ["compose.formatHtml", "compose.formatPlain"] {
        let (open, reopened) = (after(format, false, &edit), after(format, true, &edit));
        assert_eq!(lines(&reopened), lines(&open), "{format}");
        let lines = lines(&reopened);
        let sig = lines.iter().position(|l| *l == SIG).unwrap();
        assert_eq!(lines.get(sig + 1).copied(), below, "{format} {lines:?}");
    }
}

/// The owner's line that kept the original's mark isn't what is saved as its start.
#[test]
fn a_reopened_draft_whose_heading_was_joined_and_cut_apart() {
    the_same_reopened(Some(HEADING), |s| {
        run(s, "compose.type", json!({"text": "Hi"}));
        let heading = at(s, HEADING);
        let from = at(s, "Hi") + 2;
        run(s, "compose.delete", json!({"from": from, "to": heading}));
        run(s, "compose.select", json!({"from": from}));
        run(s, "compose.type", json!({"text": "\n"}));
    });
}

#[test]
fn a_reopened_draft_whose_heading_was_emptied() {
    the_same_reopened(Some("From: Kit <kit@example.org>"), |s| {
        let heading = at(s, HEADING);
        run(s, "compose.delete", json!({"from": heading, "to": heading + HEADING.len()}));
    });
}

#[test]
fn a_reopened_draft_whose_heading_has_a_manual_line_break() {
    the_same_reopened(Some("-----Original"), |s| {
        let gap = at(s, HEADING) + "-----Original".len();
        run(s, "compose.delete", json!({"from": gap, "to": gap + 1}));
        run(s, "compose.select", json!({"from": gap}));
        run(s, "compose.type", json!({"text": "\u{2028}"}));
    });
}

/// What the owner wrote below the original stays theirs: with the original gone, the signature
/// goes under it.
#[test]
fn a_reopened_draft_with_words_below_the_original() {
    for format in ["compose.formatHtml", "compose.formatPlain"] {
        for reopened in [false, true] {
            let (mut s, a, none, m) = session(true);
            run(&mut s, "mail.reply", json!({"id": m}));
            run(&mut s, format, json!({}));
            let end = at(&s, "Last line") + "Last line".len();
            run(&mut s, "compose.select", json!({"from": end}));
            run(&mut s, "compose.type", json!({"text": "\nPS mine"}));
            if reopened {
                let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
                run(&mut s, "compose.close", json!({}));
                run(&mut s, "mail.editDraft", json!({"id": id}));
            }
            let (from, to) = (at(&s, HEADING), at(&s, "PS mine"));
            run(&mut s, "compose.delete", json!({"from": from, "to": to}));
            there_and_back(&mut s, a, none);
            assert_eq!(lines(&body(&s)), ["PS mine", SIG], "{format} {reopened}");
        }
    }
}

/// The same with the original edited further down, which is then not the one that went in.
#[test]
fn a_heading_joined_and_cut_apart_above_an_edited_original() {
    the_same_reopened(Some(HEADING), |s| {
        run(s, "compose.type", json!({"text": "Hi"}));
        let (from, heading) = (at(s, "Hi") + 2, at(s, HEADING));
        run(s, "compose.delete", json!({"from": from, "to": heading}));
        run(s, "compose.select", json!({"from": from}));
        run(s, "compose.type", json!({"text": "\n"}));
        let address = at(s, " <kit@example.org>");
        run(s, "compose.delete", json!({"from": address, "to": address + " <kit@example.org>".len()}));
    });
}

/// The same with the heading itself edited.
#[test]
fn an_edited_heading_joined_and_cut_apart() {
    the_same_reopened(Some("Message-----"), |s| {
        run(s, "compose.type", json!({"text": "Hi"}));
        let (from, heading) = (at(s, "Hi") + 2, at(s, HEADING));
        run(s, "compose.delete", json!({"from": from, "to": heading}));
        run(s, "compose.select", json!({"from": from}));
        run(s, "compose.type", json!({"text": "\n"}));
        let heading = at(s, HEADING);
        run(s, "compose.delete", json!({"from": heading, "to": heading + "-----Original ".len()}));
    });
}

/// An original that quotes a message of its own: with its heading edited, the heading of the one
/// further down isn't taken for its start.
#[test]
fn an_edited_heading_above_a_quoted_one() {
    let (mut s, a, none, m) = session(true);
    s.mailbox.message_mut(m).unwrap().body.text = format!("First line\n\n{HEADING}\nFrom: Cy <cy@example.org>\nLast line");
    run(&mut s, "mail.reply", json!({"id": m}));
    run(&mut s, "compose.set", json!({"account": none, "from": ""}));
    let heading = at(&s, HEADING);
    run(&mut s, "compose.delete", json!({"from": heading, "to": heading + "-----Original".len()}));
    there_and_back(&mut s, a, none);
    let text = body(&s);
    let text = lines(&text);
    assert_eq!(text[..2], [SIG, "Message-----"], "{text:?}");
    assert!(text.contains(&HEADING), "{text:?}");
}

/// An end that isn't in the text marks nothing but the line that is known again.
#[test]
fn a_place_that_ends_beyond_the_text_leaves_the_owners_words_theirs() {
    let (mut s, a, none, m) = session(true);
    run(&mut s, "mail.reply", json!({"id": m}));
    let end = at(&s, "Last line") + "Last line".len();
    run(&mut s, "compose.select", json!({"from": end}));
    run(&mut s, "compose.type", json!({"text": "\nPS mine"}));
    let id = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    s.mailbox.message_mut(id).unwrap().quoted_at.as_mut().unwrap().below = 1_000;
    run(&mut s, "mail.editDraft", json!({"id": id}));
    assert_eq!(marks(&s), 1);
    let (from, to) = (at(&s, HEADING), at(&s, "PS mine"));
    run(&mut s, "compose.delete", json!({"from": from, "to": to}));
    there_and_back(&mut s, a, none);
    assert_eq!(lines(&body(&s)), ["PS mine", SIG]);
}

/// A draft in plain text with a line drawn across is kept in HTML: its original is known again in it.
#[test]
fn a_plain_draft_kept_in_html_knows_its_original() {
    the_same_reopened(Some(HEADING), |s| {
        run(s, "compose.type", json!({"text": "Hi\n\n\nBye\n"}));
        run(s, "compose.formatHtml", json!({}));
        run(s, "edit.paste", json!({"html": "<p>Above</p><hr><p>Below</p>"}));
        run(s, "compose.formatPlain", json!({}));
        assert!(s.compose.as_ref().unwrap().body.text().has_rules());
        let address = at(s, " <kit@example.org>");
        run(s, "compose.delete", json!({"from": address, "to": address + " <kit@example.org>".len()}));
    });
}
