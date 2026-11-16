// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The fonts an account writes in, through commands (R4.5): each slot its own, refused when it
//! isn't a font, and taken up by whatever is written from that account.

use mailcraft_model::rich::{Font, Style};
use mailcraft_model::{Account, AccountKind, FontSlot};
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

fn account(s: &Session) -> u64 {
    s.mailbox.default_account().unwrap().id
}

/// A second account, so that each one's own fonts can be told apart.
fn another(s: &mut Session) -> u64 {
    s.mailbox.add_account(Account { email: "avery@work.example".into(), name: "Work".into(), ..Default::default() })
}

fn font(s: &Session, account: u64, slot: FontSlot) -> Option<Style> {
    s.mailbox.account(account).and_then(|a| a.default_font(slot).cloned())
}

/// What the message being written would give a character typed where there is nothing to look
/// like — the font the account chose, or nothing.
fn written_in(s: &Session) -> Style {
    s.compose.as_ref().expect("a message is being written").body.default_style().clone()
}

#[test]
fn each_account_writes_in_its_own_fonts() {
    let mut s = session();
    let a = account(&s);
    let b = another(&mut s);
    let r = run(
        &mut s,
        "signature.fonts",
        json!({"account": a, "new": {"font": "Calibri", "size": 12}, "reply": {"font": "Georgia", "italic": true}, "plain": {"font": "Courier New", "size": 10}}),
    );
    assert_eq!(r["account"], json!(a));
    assert_eq!(r["new"]["size"], json!(12));
    assert_eq!(r["reply"]["italic"], json!(true));
    assert_eq!(font(&s, a, FontSlot::New).map(|f| f.size), Some(Some(12)));
    assert_eq!(font(&s, a, FontSlot::Reply).map(|f| f.italic), Some(true));
    assert_eq!(font(&s, a, FontSlot::Plain).map(|f| f.size), Some(Some(10)));
    // The other account says nothing about fonts, and one slot set alone leaves the others.
    assert!(font(&s, b, FontSlot::New).is_none() && font(&s, b, FontSlot::Reply).is_none());
    run(&mut s, "signature.fonts", json!({"account": b, "new": {"bold": true}}));
    assert_eq!(font(&s, b, FontSlot::New).map(|f| f.bold), Some(true));
    assert!(font(&s, b, FontSlot::Reply).is_none());
    assert_eq!(font(&s, a, FontSlot::New).map(|f| f.size), Some(Some(12)));
    // With no account named it is the default account's.
    run(&mut s, "signature.fonts", json!({"plain": null}));
    assert!(font(&s, a, FontSlot::Plain).is_none());
    assert!(font(&s, b, FontSlot::Plain).is_none());
}

#[test]
fn a_font_that_isnt_one_is_refused_and_changes_nothing() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Calibri", "size": 12}}));
    let before = font(&s, a, FontSlot::New);
    let junk = [
        json!({}),
        json!({"account": a}),
        json!({"new": "Calibri"}),
        json!({"new": 12}),
        json!({"new": {"font": "<script>"}}),
        json!({"new": {"font": 12}}),
        json!({"new": {"font": ""}}),
        json!({"new": {"size": 4}}),
        json!({"new": {"size": 40}}),
        json!({"new": {"size": "12"}}),
        json!({"new": {"size": 12.5}}),
        json!({"new": {"size": null, "colour": "#ff0000"}}),
        json!({"new": {"color": "red"}}),
        json!({"new": {"color": "#ff00"}}),
        json!({"new": {"bold": "yes"}}),
        json!({"new": {"font": "a".repeat(4000)}}),
        json!({"account": 999_999, "new": null}),
    ];
    // (`account` that isn't an id at all — a string, zero — says nothing, as everywhere else a
    // command takes an account, and so means the default one.)
    for params in junk {
        assert!(s.run("signature.fonts", &params).is_err(), "{params} was taken");
        assert_eq!(font(&s, a, FontSlot::New), before, "{params} changed something");
    }
    // An account a newer MailCraft added has its settings there, not here.
    let gone = s.mailbox.add_account(Account { email: "x@y.example".into(), kind: AccountKind::Unknown, ..Default::default() });
    assert!(s.run("signature.fonts", &json!({"account": gone, "new": null})).is_err());
}

#[test]
fn a_font_with_nothing_in_it_is_the_messages_own() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia"}}));
    assert!(font(&s, a, FontSlot::New).is_some());
    // All its parts off is the same as asking for nothing.
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"bold": false, "size": null}}));
    assert!(font(&s, a, FontSlot::New).is_none());
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia"}}));
    run(&mut s, "signature.fonts", json!({"account": a, "new": null}));
    assert!(font(&s, a, FontSlot::New).is_none());
}

#[test]
fn the_fonts_undo_as_one_step() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Verdana", "size": 14}, "plain": {"bold": true}}));
    assert!(font(&s, a, FontSlot::New).is_some() && font(&s, a, FontSlot::Plain).is_some());
    run(&mut s, "edit.undo", json!({}));
    assert!(font(&s, a, FontSlot::New).is_none() && font(&s, a, FontSlot::Plain).is_none());
    run(&mut s, "edit.redo", json!({}));
    assert!(font(&s, a, FontSlot::New).is_some() && font(&s, a, FontSlot::Plain).is_some());
}

#[test]
fn a_new_message_is_written_in_the_accounts_font_and_the_signature_keeps_its_own() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.set", json!({"name": "Bold", "text": "Avery Quinn", "default": true, "account": a}));
    run(&mut s, "signature.open", json!({"name": "Bold"}));
    run(&mut s, "compose.select", json!({"from": 0, "to": 5}));
    run(&mut s, "format.bold", json!({}));
    run(&mut s, "signature.save", json!({"name": "Bold"}));
    run(&mut s, "signature.close", json!({"name": "Bold"}));
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia", "size": 14}}));

    run(&mut s, "mail.new", json!({"account": a}));
    // The line above the signature has nothing to look like, so it takes the account's font.
    run(&mut s, "compose.type", json!({"text": "Hello"}));
    let c = s.compose.as_ref().unwrap();
    let first = c.body.text().paragraphs().first().expect("a paragraph");
    assert_eq!(first.runs[0].style.font, Font::parse("Georgia"));
    assert_eq!(first.runs[0].style.size, Some(14));
    // The signature below is still its own bold self.
    let last = c.body.text().paragraphs().last().expect("a paragraph");
    assert!(last.runs.iter().any(|r| r.style.bold && r.style.font.is_none()), "{last:?}");
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn a_reply_takes_the_reply_font() {
    let mut s = session();
    let a = account(&s);
    let georgia = Style { font: Font::parse("Georgia"), italic: true, ..Style::default() };
    let courier = Style { font: Font::parse("Courier New"), size: Some(10), ..Style::default() };
    run(
        &mut s,
        "signature.fonts",
        json!({"account": a, "new": {"font": "Arial"}, "reply": {"font": "Georgia", "italic": true}, "plain": {"font": "Courier New", "size": 10}}),
    );
    // An HTML original: what is written above it is HTML, and takes the reply font.
    let html = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_some()).expect("an HTML message in the sample").id;
    run(&mut s, "mail.select", json!({"id": html}));
    run(&mut s, "mail.reply", json!({}));
    assert_eq!(written_in(&s), georgia);
    run(&mut s, "compose.discard", json!({}));
    run(&mut s, "mail.select", json!({"id": html}));
    run(&mut s, "mail.forward", json!({"id": html}));
    assert_eq!(written_in(&s), georgia);
    run(&mut s, "compose.discard", json!({}));
    // A plain-text original: the reply is plain text too, so it is written in the plain font.
    let plain = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_none()).expect("a plain-text message in the sample").id;
    run(&mut s, "mail.select", json!({"id": plain}));
    run(&mut s, "mail.reply", json!({}));
    assert_eq!(written_in(&s), courier);
    run(&mut s, "compose.discard", json!({}));
    // Forwarded whole, nothing of the original is written in: it is a new message.
    run(&mut s, "mail.select", json!({"id": plain}));
    run(&mut s, "mail.forwardAsAttachment", json!({"id": plain}));
    assert_eq!(written_in(&s), Style { font: Font::parse("Arial"), ..Style::default() });
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn a_plain_text_message_takes_the_plain_font() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia"}, "plain": {"font": "Courier New", "size": 10}}));
    run(&mut s, "mail.new", json!({"account": a}));
    assert_eq!(written_in(&s).font, Font::parse("Georgia"));
    // Plain text carries no font of its own, so the account's plain font is what is written in.
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).font, Font::parse("Courier New"));
    assert_eq!(written_in(&s).size, Some(10));
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).font, Font::parse("Georgia"));
    // A plain draft reopened takes it again.
    run(&mut s, "compose.formatPlain", json!({}));
    run(&mut s, "compose.type", json!({"text": "Note"}));
    let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().expect("a draft");
    // Put aside for another message (which keeps the draft), then opened again.
    run(&mut s, "mail.new", json!({"account": a}));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert_eq!(written_in(&s).font, Font::parse("Courier New"));
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn changing_from_takes_the_other_accounts_font() {
    let mut s = session();
    let a = account(&s);
    let b = another(&mut s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia"}}));
    run(&mut s, "signature.fonts", json!({"account": b, "new": {"font": "Verdana", "size": 16}}));
    run(&mut s, "mail.new", json!({"account": a}));
    assert_eq!(written_in(&s).font, Font::parse("Georgia"));
    run(&mut s, "compose.set", json!({"account": b}));
    assert_eq!(written_in(&s).font, Font::parse("Verdana"));
    assert_eq!(written_in(&s).size, Some(16));
    // The same account again changes nothing.
    run(&mut s, "compose.set", json!({"account": b, "subject": "Hi"}));
    assert_eq!(written_in(&s).font, Font::parse("Verdana"));
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn an_account_with_no_font_writes_as_it_always_did() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "mail.new", json!({"account": a}));
    assert!(written_in(&s).is_plain());
    run(&mut s, "compose.type", json!({"text": "Hello"}));
    let c = s.compose.as_ref().unwrap();
    assert!(c.body.text().paragraphs().first().expect("a paragraph").runs.iter().all(|r| r.style.is_plain()));
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn a_forward_saved_and_reopened_goes_on_in_the_reply_font() {
    let mut s = session();
    let a = account(&s);
    let georgia = Style { font: Font::parse("Georgia"), italic: true, ..Style::default() };
    let arial = Style { font: Font::parse("Arial"), ..Style::default() };
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Arial"}, "reply": {"font": "Georgia", "italic": true}}));
    let html = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_some()).expect("an HTML message in the sample").id;
    run(&mut s, "mail.forward", json!({"id": html}));
    assert_eq!(written_in(&s), georgia);
    run(&mut s, "compose.type", json!({"text": "Over"}));
    let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().expect("a draft");
    // A forward leaves `in_reply_to` empty, so reopening it knows it is a forward only from what
    // the draft answers; what goes on being written there takes the reply font again.
    run(&mut s, "mail.new", json!({"account": a}));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert_eq!(written_in(&s), georgia, "the reopened forward is still a forward");
    assert_ne!(written_in(&s), arial);
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn a_reply_draft_keeps_its_slot_when_the_account_changes() {
    let mut s = session();
    let a = account(&s);
    let b = another(&mut s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Arial"}, "reply": {"font": "Georgia"}}));
    run(&mut s, "signature.fonts", json!({"account": b, "new": {"font": "Verdana"}, "reply": {"font": "Courier New"}}));
    let html = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_some()).expect("an HTML message in the sample").id;
    run(&mut s, "mail.reply", json!({"id": html}));
    run(&mut s, "compose.type", json!({"text": "Note"}));
    let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().expect("a draft");
    run(&mut s, "mail.new", json!({"account": a}));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert_eq!(written_in(&s).font, Font::parse("Georgia"));
    // Sent from the other account, it is still a reply: its reply font, not its new-message one.
    run(&mut s, "compose.set", json!({"account": b}));
    assert_eq!(written_in(&s).font, Font::parse("Courier New"), "the reply slot is kept across the account");
    // And a format change keeps it too: plain text has a slot of its own.
    run(&mut s, "signature.fonts", json!({"account": b, "plain": {"font": "Tahoma"}}));
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).font, Font::parse("Tahoma"));
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).font, Font::parse("Courier New"));
    run(&mut s, "compose.discard", json!({}));
}

#[test]
fn a_reply_to_a_message_read_as_plain_text_is_written_in_the_plain_font() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "reply": {"font": "Georgia"}, "plain": {"font": "Courier New"}}));
    let html = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_some()).expect("an HTML message in the sample").id;
    // Read as plain text, the reply is plain text too — which is what the plain font is for.
    s.read_at(html, crate::ReadIn::Pane, mailcraft_html::Env::default(), true);
    run(&mut s, "mail.reply", json!({"id": html}));
    let c = s.compose.as_ref().expect("a reply is being written");
    assert_eq!(c.format, crate::BodyFormat::Plain);
    assert_eq!(written_in(&s).font, Font::parse("Courier New"), "plain text is written in the plain font");
    run(&mut s, "compose.discard", json!({}));
    // Read as HTML, the same reply takes the reply font.
    s.read_at(html, crate::ReadIn::Pane, mailcraft_html::Env::default(), false);
    run(&mut s, "mail.reply", json!({"id": html}));
    assert_eq!(written_in(&s).font, Font::parse("Georgia"));
    run(&mut s, "compose.discard", json!({}));
}

/// The look the text already written in the message has: the first character's, which is what a
/// command that sets a body writes it in.
fn written_as(s: &Session) -> Style {
    s.compose.as_ref().expect("a message is being written").body.text().style_at(0)
}

/// A message written by a command rather than at the keyboard — a body set on a message being
/// written, or given with it — is written in the account's font too, as though it had been typed
/// there (#1549).
#[test]
fn a_body_written_by_a_command_takes_the_accounts_font() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Calibri", "size": 12}}));
    run(&mut s, "mail.new", json!({"account": a}));
    run(&mut s, "compose.set", json!({"body": "Written by a script."}));
    let style = written_as(&s);
    assert_eq!(style.font, Font::parse("Calibri"));
    assert_eq!(style.size, Some(12));
    // Given with the message itself, the same.
    run(&mut s, "compose.discard", json!({}));
    run(&mut s, "mail.new", json!({"account": a, "body": "From the start."}));
    assert_eq!(written_as(&s).font, Font::parse("Calibri"));
    // A reply's body, set by a command over the quoted original: the reply font. The quote has no
    // look of its own to keep, so nothing is borrowed from it.
    run(&mut s, "compose.discard", json!({}));
    run(&mut s, "signature.fonts", json!({"account": a, "reply": {"font": "Georgia"}}));
    let html = s.mailbox.messages.values().find(|m| m.account == a && m.body.html.is_some()).expect("an HTML message in the sample").id;
    run(&mut s, "mail.reply", json!({"id": html}));
    run(&mut s, "compose.set", json!({"body": "The answer."}));
    assert_eq!(written_as(&s).font, Font::parse("Georgia"), "what the command wrote, at least");
    run(&mut s, "compose.discard", json!({}));
}

/// A look the owner chose is kept when a command rewrites the body around it: only where nothing
/// was chosen does the account's font come in.
#[test]
fn a_chosen_look_survives_a_body_set_by_a_command() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Calibri"}}));
    run(&mut s, "mail.new", json!({"account": a, "body": "Hello."}));
    run(&mut s, "format.bold", json!({"from": 0, "to": 6}));
    run(&mut s, "compose.set", json!({"body": "Hello!!!"}));
    let c = s.compose.as_ref().expect("a message is being written");
    assert!(c.body.text().style_at(0).bold, "the bold that was chosen is still there");
    assert!(c.body.text().style_at(7).bold, "and what was added next to it is written the same way");
    assert_eq!(c.body.text().style_at(7).font, Font::parse("Calibri"));
    run(&mut s, "compose.discard", json!({}));
}

/// A body set while the message goes to another account is written in that account's font, not
/// in the one the message was begun in (#1549).
#[test]
fn a_body_set_while_the_account_changes_is_written_in_the_new_account_s_font() {
    let mut s = session();
    let a = account(&s);
    let b = another(&mut s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Georgia"}}));
    run(&mut s, "signature.fonts", json!({"account": b, "new": {"font": "Calibri"}}));
    run(&mut s, "mail.new", json!({"account": a}));
    run(&mut s, "compose.set", json!({"account": b, "body": "hello"}));
    assert_eq!(written_as(&s).font, Font::parse("Calibri"), "written in the account it now goes from");
    run(&mut s, "compose.discard", json!({}));
}

/// A whole body set by a command is written in the font the message is being written in, not in
/// the look of wherever the caret happened to be: bold ready for the next character typed is not
/// bold for everything the command writes (#1549).
#[test]
fn a_body_set_by_a_command_is_not_written_in_the_caret_s_look() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Calibri"}}));
    run(&mut s, "mail.new", json!({"account": a, "body": "abcZ"}));
    run(&mut s, "format.bold", json!({"from": 3, "to": 4}));
    // Bold is ready for the next character typed at the caret, which sits in plain text.
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "format.bold", json!({}));
    run(&mut s, "compose.set", json!({"body": "aXbc\nZ"}));
    let c = s.compose.as_ref().expect("a message is being written");
    assert_eq!(c.body.text().text(), "aXbc\nZ");
    assert!(
        !c.body.text().style_at(2).bold,
        "X lands where nothing was chosen, so it is written in the message's own font, not in the bold the caret had ready"
    );
    run(&mut s, "compose.discard", json!({}));
}

/// A draft kept with its HTML because it was saved as plain text with a picture in it comes back
/// as plain text, and what goes on being written in it is written in the plain-text font — the
/// format it is reopened in decides, not which parts the saved message happens to have (#1549).
#[test]
fn a_draft_reopened_as_plain_text_goes_on_being_written_in_the_plain_font() {
    let mut s = session();
    let a = account(&s);
    run(&mut s, "signature.fonts", json!({"account": a, "new": {"font": "Calibri", "size": 12}, "plain": {"font": "Courier New", "size": 10}}));
    let drafts = s.mailbox.folder_of_kind(a, mailcraft_model::FolderKind::Drafts).unwrap();
    let id = s
        .mailbox
        .add_message(mailcraft_model::Message {
            folder: drafts,
            account: a,
            draft: true,
            // How such a draft is kept: the HTML stays so nothing of it is lost, and `draftPlain`
            // is what says it is written as plain text.
            draft_plain: true,
            subject: "A plain draft".into(),
            body: mailcraft_model::Body { text: "Written plain".into(), html: Some("<p>Written plain</p>".into()) },
            ..Default::default()
        })
        .unwrap();
    run(&mut s, "mail.editDraft", json!({"id": id}));
    let c = s.compose.as_ref().expect("the draft is open");
    assert_eq!(c.format, crate::BodyFormat::Plain, "reopened as plain text");
    assert_eq!(written_in(&s).size, Some(10), "the plain-text font, not the new-message one");
}

/// A message sent from an online archive is sent again through the account that owns it, and what
/// goes on being written in it is written in that account's font, not the archive's (#1549).
#[test]
fn a_message_resent_from_an_archive_is_written_in_its_owner_s_font() {
    let mut s = Session::empty();
    let owner = run(
        &mut s,
        "account.add",
        json!({"email": "ada@corp.example", "kind": "exchange", "ews": {"url": "https://mail.corp.example/EWS/Exchange.asmx"}}),
    )["id"]
        .as_u64()
        .unwrap();
    let archive = s.mailbox.add_archive(owner).unwrap();
    let folder = s.mailbox.add_folder(archive, None, "Sent 2019").unwrap();
    // The archive and its owner each have fonts of their own, so the one taken is told apart.
    run(&mut s, "signature.fonts", json!({"account": archive, "new": {"font": "Arial", "size": 11}, "plain": {"font": "Arial", "size": 11}}));
    run(&mut s, "signature.fonts", json!({"account": owner, "new": {"font": "Calibri", "size": 12}, "plain": {"font": "Calibri", "size": 14}}));
    let sent = |s: &mut Session, html: Option<&str>| {
        s.mailbox
            .add_message(mailcraft_model::Message {
                folder,
                account: archive,
                from: mailcraft_model::Address::new("Ada", "ada@corp.example"),
                subject: "An old report".into(),
                date: 1_790_000_000,
                body: mailcraft_model::Body { text: "As it was sent.".into(), html: html.map(str::to_string) },
                ..Default::default()
            })
            .unwrap()
    };
    // Sent again as it was: a plain-text message goes on being written in the owner's plain-text
    // font, an HTML one in the owner's new-message font — the archive's own fonts are left alone.
    let plain = sent(&mut s, None);
    run(&mut s, "mail.resend", json!({"id": plain}));
    let c = s.compose.as_ref().expect("the message is open to be sent again");
    assert_eq!(c.account, owner, "sent again by the account that owns the archive");
    assert_eq!(written_in(&s).size, Some(14), "the owner's plain-text font");
    assert!(c.body.text().text().starts_with("As it was sent."), "what was sent keeps its own look");
    run(&mut s, "compose.discard", json!({}));
    let rich = sent(&mut s, Some("<p>As it was sent.</p>"));
    run(&mut s, "mail.resend", json!({"id": rich}));
    assert_eq!(written_in(&s).size, Some(12), "the owner's new-message font");
}

/// A session whose account chose a font for each of the three slots, and a sent message that
/// answered one — the shape a message sent again keeps, header and all.
fn sent_reply() -> (Session, u64) {
    let mut s = session();
    let a = account(&s);
    let email = s.mailbox.account(a).map(|a| a.email.clone()).unwrap_or_default();
    run(
        &mut s,
        "signature.fonts",
        json!({"account": a, "new": {"font": "Calibri", "size": 12}, "reply": {"font": "Georgia", "size": 16}, "plain": {"font": "Courier New", "size": 10}}),
    );
    let sent = s
        .mailbox
        .add_message(mailcraft_model::Message {
            folder: s.mailbox.folder_of_kind(a, mailcraft_model::FolderKind::Sent).unwrap(),
            account: a,
            from: mailcraft_model::Address::new("Avery Quinn", email),
            in_reply_to: "<lisbon@lumen.example>".into(),
            subject: "Re: Lisbon conference travel".into(),
            date: 1_790_000_000,
            body: mailcraft_model::Body { text: "As it was sent.".into(), html: Some("<p>As it was sent.</p>".into()) },
            ..Default::default()
        })
        .unwrap();
    run(&mut s, "mail.resend", json!({"id": sent}));
    (s, sent)
}

/// A message sent again is a new message even though it kept where the original's replies went:
/// what is written on it is written in the new-message font, and stays there when the format is
/// turned over and back (#1549).
#[test]
fn a_message_sent_again_goes_on_being_written_in_the_new_message_font() {
    let (mut s, _) = sent_reply();
    assert_eq!(written_in(&s).size, Some(12), "sent again as a new message, not as an answer");
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).size, Some(10), "plain text is written in the plain-text font");
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).size, Some(12), "back in HTML it is still the new-message font, not the reply one");
}

/// Saving what was sent again as a draft doesn't make it an answer: it is written in the
/// new-message font before the save and after it, when the format is turned over (#1549).
#[test]
fn a_message_sent_again_and_saved_is_written_in_the_new_message_font() {
    let (mut s, _) = sent_reply();
    run(&mut s, "compose.saveDraft", json!({}));
    assert!(s.compose.as_ref().expect("still being written").draft.is_some(), "kept as a draft");
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).size, Some(10), "plain text is written in the plain-text font");
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).size, Some(12), "still the new-message font, not the reply one, now that it is a draft");
}

/// A message sent again, saved, closed and opened again is still the new message it was: what is
/// written on it is written in the new-message font, through a format turned over and through
/// another account. A draft that really answers a message is opened again as the answer it is, and
/// keeps the reply font through the same changes (#1549).
#[test]
fn a_message_sent_again_and_reopened_is_written_in_the_new_message_font() {
    let (mut s, _) = sent_reply();
    // A second account with fonts of its own, so a font taken from it is told from the first's.
    let b = another(&mut s);
    run(
        &mut s,
        "signature.fonts",
        json!({"account": b, "new": {"font": "Arial", "size": 13}, "reply": {"font": "Times New Roman", "size": 17}, "plain": {"font": "Courier New", "size": 11}}),
    );
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().expect("still being written").draft.unwrap_or_default();
    run(&mut s, "compose.close", json!({}));
    assert!(s.compose.is_none(), "the message is closed, the draft kept");
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert_eq!(written_in(&s).size, Some(12), "opened again as the new message it was, not as an answer");
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).size, Some(10), "plain text is written in the plain-text font");
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).size, Some(12), "back in HTML it is still the new-message font");
    run(&mut s, "compose.set", json!({"account": b}));
    assert_eq!(written_in(&s).size, Some(13), "the other account's new-message font, not its reply one");
    // A draft that really answers a message: saved, closed and opened again, it is still a reply,
    // and stays one through the same changes.
    run(&mut s, "compose.discard", json!({}));
    let inbox = s.mailbox.folders.iter().find(|f| f.kind == mailcraft_model::FolderKind::Inbox).map(|f| f.id).unwrap_or_default();
    let original = s.mailbox.messages.values().find(|m| m.folder == inbox).map(|m| m.id).unwrap_or_default();
    run(&mut s, "mail.reply", json!({"id": original}));
    // In HTML, so that what it is reopened in is the reply font and not the plain-text one.
    run(&mut s, "compose.formatHtml", json!({}));
    run(&mut s, "compose.saveDraft", json!({}));
    let answer = s.compose.as_ref().expect("still being written").draft.unwrap_or_default();
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "mail.editDraft", json!({"id": answer}));
    assert_eq!(written_in(&s).size, Some(16), "a reply draft is opened again as the answer it is");
    run(&mut s, "compose.formatPlain", json!({}));
    assert_eq!(written_in(&s).size, Some(10), "plain text is written in the plain-text font");
    run(&mut s, "compose.formatHtml", json!({}));
    assert_eq!(written_in(&s).size, Some(16), "back in HTML it is still the reply font");
    run(&mut s, "compose.set", json!({"account": b}));
    assert_eq!(written_in(&s).size, Some(17), "the other account's reply font, as the answer it is");
}
