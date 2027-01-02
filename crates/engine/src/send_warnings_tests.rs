// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Send warnings in a session (#509): `compose.send` refuses a message with one unless told to
//! send anyway, moves the people outside the organisation to Bcc when told to, and measures
//! against the contacts and Sent Items as the sender warnings do.
//!
//! The people and domains are invented.

use mailcraft_model::{Address, Attachment, FolderKind, Message};
use serde_json::{Value, json};

use crate::Session;
use crate::send_warnings::Lines;

const FIVE_AT_TWO: &str =
    "a.one@brightfield.example; b.two@brightfield.example; c.three@brightfield.example; d.four@corvid.example; e.five@corvid.example";

/// Avery's local account at Lumen, who keeps Lin at Harbor Works as a contact.
fn session() -> Session {
    let mut s = Session::empty();
    s.run("account.add", &json!({"email": "avery@lumen.example", "displayName": "Avery Quinn"})).unwrap();
    s.run("people.new", &json!({"displayName": "Lin Zhao", "email": "lin.zhao@harborworks.example"})).unwrap();
    s
}

fn write(s: &mut Session, to: &str, cc: &str) {
    s.run("mail.new", &json!({"to": to, "cc": cc, "subject": "Plans"})).unwrap();
}

fn sent(s: &Session) -> Vec<&Message> {
    let out: Vec<u64> = s.mailbox.folders.iter().filter(|f| matches!(f.kind, FolderKind::Sent | FolderKind::Outbox)).map(|f| f.id).collect();
    s.mailbox.messages.values().filter(|m| out.contains(&m.folder) && m.subject == "Plans").map(|m| &**m).collect()
}

fn kinds(s: &mut Session) -> Vec<&'static str> {
    s.send_warnings(&json!({})).iter().map(|w| w.kind()).collect()
}

#[test]
fn a_lookalike_recipient_is_refused_until_the_owner_says_send_anyway() {
    let mut s = session();
    write(&mut s, "lin.zhao@harborwork.example", "");
    assert_eq!(kinds(&mut s), ["lookalikeRecipient"]);
    let e = s.run("compose.send", &json!({})).unwrap_err().to_string();
    assert!(e.contains("lookalikeRecipient lin.zhao@harborwork.example (like harborworks.example)") && e.contains("\"confirmed\": true"), "{e}");
    // Nothing went, and the message is still being written.
    assert!(sent(&s).is_empty());
    assert!(s.compose.is_some());
    // Junk where a yes would be is no yes.
    for junk in [json!({"confirmed": "true"}), json!({"confirmed": 1}), json!({"confirmed": null}), json!({"confirmed": false})] {
        assert!(s.run("compose.send", &junk).is_err(), "{junk}");
    }
    s.run("compose.send", &json!({"confirmed": true})).unwrap();
    assert_eq!(sent(&s).len(), 1);
}

#[test]
fn ordinary_mail_goes_as_before() {
    let mut s = session();
    // The contact, in another case; a colleague; the owner; somebody new at an unrelated domain.
    write(&mut s, "LIN.ZHAO@harborworks.example; jordan@lumen.example", "avery@lumen.example; hello@kestrel.example");
    assert!(kinds(&mut s).is_empty());
    s.run("compose.send", &json!({})).unwrap();
    assert_eq!(sent(&s).len(), 1);
}

#[test]
fn whoever_mail_went_to_is_known_from_then_on() {
    let mut s = session();
    write(&mut s, "pat.morgan@harborwork.example", "");
    s.run("compose.send", &json!({"confirmed": true})).unwrap();
    // Written to once, the address is somebody the owner writes to.
    write(&mut s, "pat.morgan@harborwork.example", "");
    assert!(kinds(&mut s).is_empty());
    s.run("compose.send", &json!({})).unwrap();
    // And somebody one letter from it is asked about.
    write(&mut s, "pat.morgen@harborwork.example", "");
    assert_eq!(kinds(&mut s), ["lookalikeRecipient"]);
}

#[test]
fn outsiders_who_would_see_each_other_are_asked_about_and_can_go_to_bcc() {
    let mut s = session();
    write(&mut s, "Maya Okafor <maya@lumen.example>; Bea Two <b.two@brightfield.example>", FIVE_AT_TWO);
    assert_eq!(kinds(&mut s), ["outsidersSeeEachOther"]);
    let e = s.run("compose.send", &json!({})).unwrap_err().to_string();
    assert!(e.contains("outsidersSeeEachOther (5 at 2 domains in To and Cc)") && e.contains("\"moveToBcc\": true"), "{e}");
    // As Move to Bcc would send it: nothing left to ask.
    assert!(s.send_warnings(&json!({"moveToBcc": true})).is_empty());
    let id = s.run("compose.send", &json!({"moveToBcc": true})).unwrap()["id"].as_u64().unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.to, vec![Address::new("Maya Okafor", "maya@lumen.example")]);
    assert!(m.cc.is_empty());
    let bcc: Vec<&str> = m.bcc.iter().map(|a| a.email.as_str()).collect();
    assert_eq!(
        bcc,
        ["b.two@brightfield.example", "a.one@brightfield.example", "c.three@brightfield.example", "d.four@corvid.example", "e.five@corvid.example"]
    );
    assert_eq!(m.bcc[0].name, "Bea Two");
}

#[test]
fn move_to_bcc_still_asks_about_a_lookalike() {
    let mut s = session();
    write(&mut s, &format!("{FIVE_AT_TWO}; lin.zhao@harborwork.example"), "");
    assert_eq!(kinds(&mut s), ["lookalikeRecipient", "outsidersSeeEachOther"]);
    assert_eq!(s.send_warnings(&json!({"moveToBcc": true})).iter().map(|w| w.kind()).collect::<Vec<_>>(), ["lookalikeRecipient"]);
    let e = s.run("compose.send", &json!({"moveToBcc": true})).unwrap_err().to_string();
    assert!(e.contains("lookalikeRecipient") && !e.contains("outsidersSeeEachOther"), "{e}");
    // Refused, the message is as it was written: nobody was moved.
    assert_eq!(s.compose.as_ref().unwrap().to, format!("{FIVE_AT_TWO}; lin.zhao@harborwork.example"));
    assert!(s.compose.as_ref().unwrap().bcc.is_empty());
    s.run("compose.send", &json!({"moveToBcc": true, "confirmed": true})).unwrap();
    assert!(sent(&s)[0].to.is_empty());
}

#[test]
fn a_reply_all_to_people_who_saw_each_other_already_goes() {
    let mut s = session();
    let inbox = s.mailbox.folders.iter().find(|f| f.kind == FolderKind::Inbox).unwrap().id;
    let account = s.mailbox.accounts[0].id;
    let list: Vec<Address> = Address::parse_list(FIVE_AT_TWO);
    let original = Message {
        account,
        folder: inbox,
        from: list[0].clone(),
        to: vec![Address::new("Avery Quinn", "avery@lumen.example")],
        cc: list[1..].to_vec(),
        subject: "Kick-off".into(),
        message_id: "kick-off@brightfield.example".into(),
        ..Message::default()
    };
    let id = s.mailbox.add_message(original).unwrap();
    s.run("mail.replyAll", &json!({"id": id})).unwrap();
    assert!(kinds(&mut s).is_empty(), "they saw each other on the message replied to");
    // One more outsider sees them all.
    let c = s.compose.as_mut().unwrap();
    c.cc.push_str("; f.six@kestrel.example");
    assert_eq!(kinds(&mut s), ["outsidersSeeEachOther"]);
    // A draft of the reply, opened again, knows its original too.
    let c = s.compose.as_mut().unwrap();
    c.cc = c.cc.replace("; f.six@kestrel.example", "");
    s.run("compose.saveDraft", &json!({})).unwrap();
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    s.run("compose.close", &json!({})).unwrap();
    s.run("mail.editDraft", &json!({"id": draft})).unwrap();
    assert!(Lines::of(&s).unwrap().original.is_some());
    assert!(kinds(&mut s).is_empty());
}

#[test]
fn a_typed_line_with_nobody_to_move_stays_as_it_was() {
    let mut s = session();
    write(&mut s, "jordan@lumen.example , maya@lumen.example", "");
    let lines = Lines::of(&s).unwrap();
    assert_eq!(s.outsiders_to_bcc(&lines), lines);
}

#[test]
fn hostile_send_params_never_panic() {
    let mut s = session();
    write(&mut s, FIVE_AT_TWO, "");
    for junk in [Value::Null, json!([]), json!("x"), json!({"moveToBcc": "yes"}), json!({"moveToBcc": [true], "confirmed": {}})] {
        let _ = s.send_warnings(&junk);
        assert!(s.run("compose.send", &junk).is_err(), "{junk}");
    }
}

#[test]
fn padding_with_a_known_address_doesnt_get_a_lookalike_past_compose_send() {
    let mut s = session();
    let padding = vec!["lin.zhao@harborworks.example"; mailcraft_model::send_warnings::MAX_RECIPIENTS + 1].join("; ");
    write(&mut s, &format!("{padding}; lin.zhao@harborwork.example"), "");
    let e = s.run("compose.send", &json!({})).unwrap_err().to_string();
    assert!(e.contains("lookalikeRecipient lin.zhao@harborwork.example"), "{e}");
    assert!(sent(&s).is_empty());
}

#[test]
fn more_recipients_than_are_checked_need_the_owners_say() {
    let mut s = session();
    let many: Vec<String> = (0..=mailcraft_model::send_warnings::MAX_RECIPIENTS).map(|i| format!("p{i}@lumen.example")).collect();
    write(&mut s, &many.join("; "), "");
    let e = s.run("compose.send", &json!({})).unwrap_err().to_string();
    assert!(e.contains("tooManyRecipients"), "{e}");
    s.run("compose.send", &json!({"confirmed": true})).unwrap();
    assert_eq!(sent(&s).len(), 1);
}

#[test]
fn a_message_named_by_an_id_written_as_a_fraction_is_measured_too() {
    // `compose.send` takes `3.0` for the id 3; its warnings and its recipient lines are of that
    // message too, so a yes asked about one message is never measured against nothing.
    let mut s = session();
    write(&mut s, "lin.zhao@harborwork.example", "");
    let id = s.compose_id().unwrap();
    let as_float = json!({"compose": id as f64});
    assert_eq!(s.send_warnings(&as_float).iter().map(|w| w.kind()).collect::<Vec<_>>(), ["lookalikeRecipient"]);
    assert!(Lines::named(&s, &as_float).is_some());
    assert!(s.send_warnings(&json!({"compose": 0.5})).is_empty() && Lines::named(&s, &json!({"compose": 0.5})).is_none());
}

/// A message to a contact, with `subject` and the owner's text `body`.
fn say(s: &mut Session, subject: &str, body: &str) {
    s.run("mail.new", &json!({"to": "lin.zhao@harborworks.example", "subject": subject, "body": body})).unwrap();
}

const PDF: &str = "JVBERi0xLjQK";

#[test]
fn a_message_that_says_a_file_comes_with_it_and_has_none_is_warned_about() {
    let mut s = session();
    say(&mut s, "Plans", "Hello Lin,\nplease see the attached plan.");
    assert_eq!(s.send_warnings(&json!({})).iter().map(|w| w.json()).collect::<Vec<_>>(), [json!({"kind": "missingAttachment", "word": "attached"})]);
    // With a file, no more.
    s.run("compose.attach", &json!({"name": "plan.pdf", "data": PDF})).unwrap();
    assert!(kinds(&mut s).is_empty());
    // The subject counts too.
    say(&mut s, "Plan attached", "Hello Lin");
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
    // And nothing is said of a message without such a word.
    say(&mut s, "Plans", "Hello Lin, see you at ten.");
    assert!(kinds(&mut s).is_empty());
}

#[test]
fn a_forgotten_attachment_stops_no_script_and_no_phone() {
    let mut s = session();
    say(&mut s, "Plans", "The plan is attached.");
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
    s.run("compose.send", &json!({})).unwrap();
    assert_eq!(sent(&s).len(), 1);
}

#[test]
fn the_owner_can_turn_the_question_off() {
    let mut s = session();
    say(&mut s, "Plans", "The plan is attached.");
    s.run("file.options", &json!({"attachmentReminder": false})).unwrap();
    assert!(kinds(&mut s).is_empty());
    s.run("file.options", &json!({"attachmentReminder": true})).unwrap();
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
}

#[test]
fn a_picture_put_in_the_text_is_what_was_meant() {
    let mut s = session();
    say(&mut s, "Plans", "The plan is attached.");
    let mut png = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    png.resize(png.len() + 8, 7);
    s.run("insert.picture", &json!({"data": mailcraft_charset::base64::STANDARD.encode(png), "file": "plan.png"})).unwrap();
    assert!(kinds(&mut s).is_empty());
    // Plain Text leaves it out, so nothing goes with the message then.
    s.run("compose.formatPlain", &json!({})).unwrap();
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
    s.run("compose.formatHtml", &json!({})).unwrap();
    assert!(kinds(&mut s).is_empty());
}

#[test]
fn a_signatures_words_are_not_the_owners() {
    let mut s = session();
    let account = s.mailbox.accounts[0].id;
    s.run("signature.set", &json!({"name": "Work", "text": "Avery\nThe attached files are confidential.", "account": account, "default": true}))
        .unwrap();
    say(&mut s, "Plans", "See you at ten.");
    let c = s.compose.as_ref().unwrap();
    assert!(c.body.plain().contains("attached files"), "the signature is there: {}", c.body.plain());
    assert!(kinds(&mut s).is_empty());
}

/// An original whose own text speaks of its attachment, answered in each way it can be quoted.
#[test]
fn the_originals_words_and_subject_are_not_the_owners() {
    for (html, edit) in [(None, false), (Some("<p>The plan is attached.</p>"), false), (Some("<p>The plan is attached.</p>"), true)] {
        let mut s = session();
        s.run("file.options", &json!({"editOriginal": edit})).unwrap();
        let account = s.mailbox.accounts[0].id;
        let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let id = s
            .mailbox
            .add_message(Message {
                account,
                folder: inbox,
                subject: "Plan attached".into(),
                from: Address::new("Lin Zhao", "lin.zhao@harborworks.example"),
                to: vec![Address::new("", "avery@lumen.example")],
                body: mailcraft_model::Body { text: "The plan is attached.\n> enclosed".into(), html: html.map(str::to_string) },
                ..Message::default()
            })
            .unwrap();
        for how in ["mail.reply", "mail.forward"] {
            s.run(how, &json!({"id": id})).unwrap();
            s.run("compose.set", &json!({"to": "lin.zhao@harborworks.example"})).unwrap();
            assert!(kinds(&mut s).is_empty(), "{how} {html:?} {edit}");
            // What the owner types above it counts.
            s.run("compose.select", &json!({"from": 0})).unwrap();
            s.run("compose.type", &json!({"text": "Mine is enclosed."})).unwrap();
            assert_eq!(kinds(&mut s), ["missingAttachment"], "{how} {html:?} {edit}");
            s.run("compose.close", &json!({"discard": true})).unwrap();
        }
    }
}

fn png() -> std::sync::Arc<Vec<u8>> {
    let mut png = b"\x89PNG\r\n\x1a\nIHDR....".to_vec();
    png.resize(png.len() + 8, 7);
    std::sync::Arc::new(png)
}

/// A message from Lin with `html` (or none) and a picture that names itself `logo@x`.
fn from_lin(s: &mut Session, html: Option<&str>) -> mailcraft_model::Id {
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let logo = Attachment {
        name: "logo.png".into(),
        mime: "image/png".into(),
        content_id: "logo@x".into(),
        inline: true,
        data: png(),
        ..Default::default()
    };
    let message = Message {
        account,
        folder: inbox,
        subject: "Plans".into(),
        from: Address::new("Lin Zhao", "lin.zhao@harborworks.example"),
        to: vec![Address::new("", "avery@lumen.example")],
        body: mailcraft_model::Body { text: "Hello".into(), html: html.map(str::to_string) },
        attachments: vec![logo],
        ..Message::default()
    };
    s.mailbox.add_message(message).unwrap()
}

fn answer(s: &mut Session, how: &str, id: mailcraft_model::Id) {
    s.run(how, &json!({"id": id})).unwrap();
    s.run("compose.set", &json!({"to": "lin.zhao@harborworks.example"})).unwrap();
    s.run("compose.select", &json!({"from": 0})).unwrap();
    s.run("compose.type", &json!({"text": "My plan is attached."})).unwrap();
}

/// The logo of the original is no file of the owner's, read-only or edited as text.
#[test]
fn a_picture_of_the_original_is_not_what_was_meant() {
    let mut s = session();
    let id = from_lin(&mut s, Some("<p>Hello <img src=\"cid:logo@x\"></p>"));
    answer(&mut s, "mail.reply", id);
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
    s.run("compose.editQuote", &json!({})).unwrap();
    assert!(!s.compose.as_ref().unwrap().body.text().pictures().is_empty(), "the logo is in the text now");
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
}

/// Forwarded from a message without HTML, a picture is shown nowhere: it goes as a file.
#[test]
fn a_forwarded_picture_that_nothing_shows_is_a_file() {
    let mut s = session();
    let id = from_lin(&mut s, None);
    answer(&mut s, "mail.forward", id);
    assert_eq!(s.compose.as_ref().unwrap().attachments.len(), 1);
    assert!(kinds(&mut s).is_empty());
}

#[test]
fn the_words_of_a_pasted_table_count() {
    let mut s = session();
    say(&mut s, "Plans", "");
    s.run("edit.paste", &json!({"html": "<table><tr><td>Hello</td><td>Please see attached plan</td></tr></table>"})).unwrap();
    assert!(!s.compose.as_ref().unwrap().body.plain().is_empty());
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
}

/// A line of its own after Shift+Enter is quoted, or not, by itself.
#[test]
fn a_line_break_ends_a_quoted_line() {
    for (text, asks) in [("Hello\u{2028}> attached", false), ("> Hello\u{2028}Mine is attached", true)] {
        let mut s = session();
        say(&mut s, "Plans", "");
        s.run("compose.type", &json!({"text": text})).unwrap();
        assert!(s.compose.as_ref().unwrap().body.text().text().contains('\u{2028}'), "one paragraph");
        assert_eq!(!kinds(&mut s).is_empty(), asks, "{text:?}");
    }
}

/// A picture of the owner's own counts wherever it was put, also among the original's text.
#[test]
fn a_picture_put_in_the_edited_original_is_what_was_meant() {
    let mut s = session();
    let id = from_lin(&mut s, Some("<p>Hello <img src=\"cid:logo@x\"></p>"));
    answer(&mut s, "mail.reply", id);
    s.run("compose.editQuote", &json!({})).unwrap();
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
    let end = s.compose.as_ref().unwrap().body.text().len();
    s.run("compose.select", &json!({"from": end})).unwrap();
    s.run("insert.picture", &json!({"data": mailcraft_charset::base64::STANDARD.encode(png().as_slice()), "file": "plan.png"})).unwrap();
    assert!(kinds(&mut s).is_empty());
}

/// In Plain Text a forward sends the pictures its original showed as files; a reply sends none.
#[test]
fn a_plain_text_forward_sends_the_originals_pictures_as_files() {
    for (how, asks) in [("mail.forward", false), ("mail.reply", true)] {
        let mut s = session();
        let id = from_lin(&mut s, Some("<p>Hello <img src=\"cid:logo@x\"></p>"));
        answer(&mut s, how, id);
        assert_eq!(kinds(&mut s), ["missingAttachment"], "{how}");
        s.run("compose.formatPlain", &json!({})).unwrap();
        assert_eq!(!kinds(&mut s).is_empty(), asks, "{how}");
    }
}

/// A draft opened again has its signature as plain words: they are still not the owner's.
#[test]
fn a_signature_in_a_draft_opened_again_is_not_the_owners() {
    for plain in [false, true] {
        let mut s = session();
        let account = s.mailbox.accounts[0].id;
        let text = "Avery\nThis message and any attachments are confidential.";
        s.run("signature.set", &json!({"name": "Work", "text": text, "account": account, "default": true})).unwrap();
        for (body, asks) in [("See you at ten.", false), ("The plan is attached.", true)] {
            say(&mut s, "Plans", body);
            if plain {
                s.run("compose.formatPlain", &json!({})).unwrap();
            }
            let id = s.run("compose.saveDraft", &json!({})).unwrap()["draft"].as_u64().unwrap();
            s.run("compose.close", &json!({})).unwrap();
            s.run("mail.editDraft", &json!({"id": id})).unwrap();
            assert!(s.compose.as_ref().unwrap().body.plain().contains("any attachments"), "{plain} {body}");
            assert_eq!(!kinds(&mut s).is_empty(), asks, "{plain} {body}");
        }
    }
}

#[test]
fn a_table_at_the_end_is_the_signature_only_when_it_says_the_same() {
    let table = |cell: &str| json!({"html": format!("<table><tr><td>Avery</td><td>{cell}</td></tr></table>")});
    let mut s = session();
    say(&mut s, "Plans", "");
    s.run("edit.paste", &table("No attachments are opened here")).unwrap();
    let rich = s.compose.as_ref().unwrap().body.text().clone();
    s.mailbox.signatures.push(mailcraft_model::Signature::assemble("Work", rich, &[], Default::default()));
    assert_eq!(kinds(&mut s), Vec::<String>::new(), "the signature");
    say(&mut s, "Plans", "");
    s.run("edit.paste", &table("Please see attached plan")).unwrap();
    assert_eq!(kinds(&mut s), ["missingAttachment"]);
}
