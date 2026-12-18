// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The font and size new mail starts in (#2528): File › Options › Compose (`file.options` with
//! `composeFont` and `composeSize`), taken by what is typed in a new message, reply or forward
//! written in HTML.

use mailcraft_model::Id;
use mailcraft_model::rich::{Font, Style};
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::{BodyFormat, Compose, Prefs, Session, sample};

fn session() -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::at(sample::mailbox(now, 0), now, 0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn compose(s: &Session) -> &Compose {
    s.compose.as_ref().unwrap()
}

/// A session whose new mail starts in Fira Sans at 14 points.
fn with_look() -> Session {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Fira Sans", "composeSize": 14}));
    s
}

fn fira() -> Option<Font> {
    Font::parse("Fira Sans")
}

/// The style of the characters `from..to` of the message being written, when they all share it.
fn style(s: &Session, from: usize, to: usize) -> Style {
    let text = compose(s).body.text();
    let first = text.style_at(from + 1);
    assert!(text.all(from, to, |st| *st == first).unwrap(), "one style over {from}..{to}");
    first
}

/// Types `text` where the caret is and answers where it went.
fn typed(s: &mut Session, text: &str) -> (usize, usize) {
    let at = compose(s).body.selection().start();
    run(s, "compose.type", json!({"text": text}));
    (at, at + text.chars().count())
}

fn in_look(st: &Style) -> bool {
    st.font == fira() && st.size == Some(14)
}

fn own(st: &Style) -> bool {
    st.font.is_none() && st.size.is_none()
}

fn message(s: &Session, html: bool) -> Id {
    s.mailbox.messages.values().find(|m| m.body.html.is_some() == html && !m.draft && !m.unfetched).map(|m| m.id).unwrap()
}

#[test]
fn a_new_message_starts_in_the_font_and_size() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    let (from, to) = typed(&mut s, "Hello there");
    assert!(in_look(&style(&s, from, to)));
    // The ribbon's menus read it where nothing is typed yet as well.
    assert!(in_look(&compose(&s).body.typing_style()));
    // And it goes out with it.
    let html = mailcraft_mime_model::rich::to_html(compose(&s).body.text());
    assert!(html.contains("fira sans") && html.contains("14pt"), "{html}");
}

#[test]
fn a_reply_and_a_forward_in_html_start_in_it() {
    for command in ["mail.reply", "mail.replyAll", "mail.forward"] {
        let mut s = with_look();
        let id = message(&s, true);
        run(&mut s, command, json!({"id": id}));
        assert_eq!(compose(&s).format, BodyFormat::Html, "{command}");
        run(&mut s, "compose.select", json!({"from": 0}));
        let (from, to) = typed(&mut s, "Thanks");
        assert!(in_look(&style(&s, from, to)), "{command}");
    }
}

#[test]
fn forwarded_as_attachments_it_starts_in_it_too() {
    let mut s = with_look();
    let id = message(&s, true);
    run(&mut s, "mail.forwardAsAttachment", json!({"id": id}));
    run(&mut s, "compose.select", json!({"from": 0}));
    let (from, to) = typed(&mut s, "See attached");
    assert!(in_look(&style(&s, from, to)));
}

#[test]
fn a_reply_to_plain_text_does_not() {
    let mut s = with_look();
    let id = message(&s, false);
    run(&mut s, "mail.reply", json!({"id": id}));
    assert_eq!(compose(&s).format, BodyFormat::Plain);
    assert!(compose(&s).body.base().is_none());
    run(&mut s, "compose.select", json!({"from": 0}));
    let (from, to) = typed(&mut s, "Thanks");
    assert!(own(&style(&s, from, to)));
    // Switched to HTML afterwards, it is still in the message's own.
    run(&mut s, "compose.formatHtml", json!({}));
    let (from, to) = typed(&mut s, " again");
    assert!(own(&style(&s, from, to)));
}

#[test]
fn without_a_choice_mail_is_in_the_messages_own() {
    let mut s = session();
    assert_eq!((s.prefs.compose_font.clone(), s.prefs.compose_size), (None, None));
    run(&mut s, "mail.new", json!({}));
    let (from, to) = typed(&mut s, "Hello");
    assert!(own(&style(&s, from, to)));
}

#[test]
fn clicking_in_before_typing_keeps_it() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({"body": "Dear Ada,"}));
    // The text a link or the caller put in has the message's own; a click after it and typing
    // takes the font for new mail.
    let end = "Dear Ada,".chars().count();
    run(&mut s, "compose.select", json!({"from": 0, "to": 4}));
    run(&mut s, "compose.select", json!({"from": end}));
    let (from, to) = typed(&mut s, " hello");
    assert!(in_look(&style(&s, from, to)));
    assert!(own(&style(&s, 0, end)), "what was there is left as it was");
}

#[test]
fn text_with_its_own_font_keeps_it() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({"body": "Quoted"}));
    run(&mut s, "format.font", json!({"value": "Courier New", "from": 0, "to": 6}));
    run(&mut s, "format.size", json!({"size": 10, "from": 0, "to": 6}));
    run(&mut s, "compose.select", json!({"from": 6}));
    let (from, to) = typed(&mut s, " more");
    let st = style(&s, from, to);
    assert_eq!(st.font, Font::parse("Courier New"));
    assert_eq!(st.size, Some(10));
}

#[test]
fn the_messages_own_font_chosen_with_nothing_selected_sticks() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "format.font", json!({"value": null}));
    let (from, to) = typed(&mut s, "Plain");
    let st = style(&s, from, to);
    assert_eq!((st.font, st.size), (None, Some(14)), "the font goes, the size stays");
    // Clicking elsewhere and back doesn't bring it back.
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "compose.select", json!({"from": to}));
    let (from, to) = typed(&mut s, " still");
    assert_eq!(style(&s, from, to).font, None);
    // The size the same way.
    run(&mut s, "format.size", json!({"size": null}));
    let (from, to) = typed(&mut s, " now");
    assert!(own(&style(&s, from, to)));
}

#[test]
fn clear_formatting_with_nothing_selected_lets_go_of_it() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "format.clear", json!({}));
    let (from, to) = typed(&mut s, "Plain");
    assert!(own(&style(&s, from, to)));
    run(&mut s, "compose.select", json!({"from": to}));
    let (from, to) = typed(&mut s, " text");
    assert!(own(&style(&s, from, to)));
}

#[test]
fn a_change_to_selected_text_changes_only_that_text() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    let (from, to) = typed(&mut s, "one two");
    run(&mut s, "format.font", json!({"value": null, "from": from, "to": from + 3}));
    assert_eq!(style(&s, from, from + 3).font, None);
    assert!(in_look(&style(&s, from + 4, to)));
    // Typing on at the end still takes the font for new mail.
    run(&mut s, "compose.select", json!({"from": to}));
    let (from, to) = typed(&mut s, " three");
    assert!(in_look(&style(&s, from, to)));
    run(&mut s, "format.clear", json!({"from": 0, "to": 3}));
    assert!(own(&style(&s, 0, 3)));
    let (from, to) = typed(&mut s, "!");
    assert!(in_look(&style(&s, from, to)), "a selection cleared leaves the default on");
}

#[test]
fn plain_text_pasted_takes_it_and_pasted_formatting_keeps_its_own() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "edit.paste", json!({"text": "plain words"}));
    assert!(in_look(&style(&s, 0, 11)));
    let at = compose(&s).body.selection().start();
    run(&mut s, "edit.paste", json!({"html": "<b>bold words</b>", "text": "bold words"}));
    let st = style(&s, at, at + 10);
    assert!(st.bold && own(&Style { bold: false, ..st }), "pasted formatting is its own");
}

/// Regression (#2528 review): what was typed or pasted before in the font for new mail is no
/// reason for plain text pasted after it to go without.
#[test]
fn plain_text_pasted_after_typing_or_pasting_keeps_it() {
    // Typed, then pasted.
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    let (from, _) = typed(&mut s, "a");
    run(&mut s, "edit.paste", json!({"text": "b"}));
    assert!(in_look(&style(&s, from, from + 2)));
    // Pasted, then pasted again.
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "edit.paste", json!({"text": "a"}));
    run(&mut s, "edit.paste", json!({"text": "b"}));
    assert!(in_look(&style(&s, 0, 2)));
    // Formatted HTML after them keeps its own; the message's own chosen stays chosen.
    let at = compose(&s).body.selection().start();
    run(&mut s, "edit.paste", json!({"html": "<i>c</i>", "text": "c"}));
    let st = style(&s, at, at + 1);
    assert!(st.italic && own(&Style { italic: false, ..st }));
    run(&mut s, "format.font", json!({"value": null}));
    run(&mut s, "format.size", json!({"size": null}));
    let at = compose(&s).body.selection().start();
    run(&mut s, "edit.paste", json!({"text": "d"}));
    assert!(own(&style(&s, at, at + 1)));
}

#[test]
fn a_reopened_draft_and_a_message_sent_again_are_left_as_they_are() {
    let mut s = with_look();
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.set", json!({"to": "ada@example.org", "subject": "Draft", "body": "Old words"}));
    let draft = run(&mut s, "compose.saveDraft", json!({}))["draft"].as_u64().unwrap();
    run(&mut s, "compose.close", json!({}));
    run(&mut s, "mail.editDraft", json!({"id": draft}));
    assert!(compose(&s).body.base().is_none());
    run(&mut s, "compose.close", json!({}));

    let sent = s
        .mailbox
        .messages
        .values()
        .find(|m| m.subject == "Lisbon conference travel" && s.mailbox.folder(m.folder).is_some_and(|f| f.kind == mailcraft_model::FolderKind::Sent))
        .map(|m| m.id)
        .unwrap();
    run(&mut s, "mail.resend", json!({"id": sent}));
    assert!(compose(&s).body.base().is_none());
}

#[test]
fn bad_names_are_refused_and_sizes_kept_in_range() {
    let mut s = session();
    for bad in [
        json!({"composeFont": ""}),
        json!({"composeFont": "<script>"}),
        json!({"composeFont": 5}),
        json!({"composeFont": "x".repeat(10_000)}),
        json!({"composeSize": 7}),
        json!({"composeSize": 37}),
        json!({"composeSize": 12.5}),
        json!({"composeSize": "12"}),
        json!({"composeSize": -1}),
        // A good font with a bad size changes neither.
        json!({"composeFont": "Fira Sans", "composeSize": 99}),
    ] {
        assert!(s.run("file.options", &bad).is_err(), "{bad}");
        assert_eq!((s.prefs.compose_font.clone(), s.prefs.compose_size), (None, None), "{bad}");
    }
    for size in [8, 11, 36] {
        let r = run(&mut s, "file.options", json!({"composeSize": size}));
        assert_eq!(r["composeSize"], size);
    }
    let r = run(&mut s, "file.options", json!({"composeFont": "Fira Sans"}));
    assert_eq!(r["composeFont"], "fira sans");
    // A family with the kind of font after it, as the window's list names one.
    run(&mut s, "file.options", json!({"composeFont": "Fira Sans, sans-serif"}));
    assert_eq!(s.prefs.compose_font, Font::parse("fira sans,sans-serif"));
    // Null is the message's own again.
    let r = run(&mut s, "file.options", json!({"composeFont": null, "composeSize": null}));
    assert!(r.get("composeFont").is_none() && r.get("composeSize").is_none(), "{r}");
    assert_eq!((s.prefs.compose_font.clone(), s.prefs.compose_size), (None, None));
}

#[test]
fn the_choice_round_trips_through_the_saved_settings() {
    let mut s = with_look();
    run(&mut s, "file.options", json!({"syncMinutes": 7}));
    let saved = serde_json::to_string(&s.prefs).unwrap();
    let back: Prefs = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, s.prefs);
    assert_eq!((back.compose_font, back.compose_size), (fira(), Some(14)));
    // Settings saved before there was a choice read as none.
    let older: Prefs = serde_json::from_str(r#"{"syncMinutes": 7}"#).unwrap();
    assert_eq!((older.compose_font, older.compose_size), (None, None));
}

#[test]
fn a_value_that_cant_be_read_is_the_messages_own_and_the_rest_still_loads() {
    for (font, size) in [
        (json!(5), json!("big")),
        (json!("<b>"), json!(99)),
        (json!(""), json!(7)),
        (json!({"family": "fira"}), json!(12.5)),
        (json!(["fira"]), json!(-3)),
        (json!("x".repeat(10_000)), json!(null)),
    ] {
        let saved = json!({"syncMinutes": 7, "composeFont": font, "composeSize": size, "quoteOnReply": false});
        let back: Prefs = serde_json::from_value(saved.clone()).unwrap_or_else(|e| panic!("{saved}: {e}"));
        assert_eq!((back.compose_font, back.compose_size), (None, None), "{saved}");
        assert_eq!(back.sync_minutes, 7);
        assert!(!back.quote_on_reply);
    }
}
