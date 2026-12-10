// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The font new messages, replies and forwards start in: File › Options › Compose (#2528).

use mailcraft_model::rich::{Built, Font};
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

fn montserrat() -> Font {
    Font::parse("Montserrat").unwrap()
}

/// What the owner's typing takes in the message being written.
fn typing(s: &Session) -> (Option<Font>, Option<u8>) {
    let style = s.compose.as_ref().unwrap().body.typing_style();
    (style.font, style.size)
}

#[test]
fn a_new_message_starts_in_the_font_chosen_in_options() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    assert_eq!((s.prefs.compose_font.clone(), s.prefs.compose_size), (Some(montserrat()), Some(11)));
    run(&mut s, "mail.new", json!({}));
    assert_eq!(typing(&s), (Some(montserrat()), Some(11)));
    // What is typed is written in it.
    run(&mut s, "compose.type", json!({"text": "Hello"}));
    let text = s.compose.as_ref().unwrap().body.text().clone();
    assert_eq!(text.style_at(1).font, Some(montserrat()));
    assert_eq!(text.style_at(1).size, Some(11));
}

#[test]
fn a_reply_starts_in_it_too() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Georgia"}));
    // An HTML message: a reply to plain text is written in plain text, with no font.
    let id = s.mailbox.messages.values().find(|m| !m.draft && m.body.html.is_some()).unwrap().id;
    run(&mut s, "mail.reply", json!({"id": id}));
    assert_eq!(typing(&s), (Some(Built::Georgia.font()), None));
}

#[test]
fn a_reply_to_plain_text_is_written_without_one() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Georgia"}));
    let id = s.mailbox.messages.values().find(|m| !m.draft && m.body.html.is_none()).unwrap().id;
    run(&mut s, "mail.reply", json!({"id": id}));
    assert_eq!(typing(&s), (None, None));
}

#[test]
fn without_a_choice_a_message_is_written_in_its_own_font() {
    let mut s = session();
    run(&mut s, "mail.new", json!({}));
    assert_eq!(typing(&s), (None, None));
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    run(&mut s, "file.options", json!({"composeFont": null, "composeSize": null}));
    run(&mut s, "mail.new", json!({}));
    assert_eq!(typing(&s), (None, None));
}

#[test]
fn a_name_that_is_no_font_is_refused_and_a_size_kept_in_range() {
    let mut s = session();
    for bad in
        [json!("A;B"), json!("x\"y"), json!(""), json!(7), json!("X&#39&#59background:url(https://t.example/p)&#59&#39"), json!({"named": "A(B)"})]
    {
        assert!(s.run("file.options", &json!({"composeFont": bad})).is_err(), "{bad}");
    }
    assert_eq!(s.prefs.compose_font, None);
    run(&mut s, "file.options", json!({"composeSize": 400}));
    assert_eq!(s.prefs.compose_size, Some(mailcraft_model::rich::MAX_SIZE));
    run(&mut s, "file.options", json!({"composeSize": 1}));
    assert_eq!(s.prefs.compose_size, Some(mailcraft_model::rich::MIN_SIZE));
}

#[test]
fn the_choice_is_kept_with_the_options_and_a_bad_one_read_as_none() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    let saved = serde_json::to_value(&s.prefs).unwrap();
    assert_eq!(saved["composeFont"], json!("montserrat"));
    let back: crate::Prefs = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(back.compose_font, Some(montserrat()));
    let mut hostile = saved;
    // A value that is no font (a hand-edited file) is the message's own; the rest still loads.
    hostile["composeFont"] = json!({"family": "A<script>"});
    let back: crate::Prefs = serde_json::from_value(hostile).unwrap();
    assert_eq!(back.compose_font, None);
    assert_eq!(back.compose_size, Some(11));
}

#[test]
fn clicking_into_the_body_before_typing_keeps_the_font() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "compose.type", json!({"text": "Hi"}));
    let text = s.compose.as_ref().unwrap().body.text().clone();
    assert_eq!((text.style_at(1).font, text.style_at(1).size), (Some(montserrat()), Some(11)));
    // Choosing the message's own font for what comes next still works.
    run(&mut s, "format.font", json!({"value": null}));
    run(&mut s, "compose.type", json!({"text": " there"}));
    let text = s.compose.as_ref().unwrap().body.text().clone();
    assert_eq!(text.style_at(5).font, None);
}

#[test]
fn the_font_is_taken_back_as_file_options_gives_it() {
    let mut s = session();
    // What the preferences hold is what `file.options` takes back.
    run(&mut s, "file.options", json!({"composeFont": "Montserrat"}));
    let given = serde_json::to_value(&s.prefs).unwrap()["composeFont"].clone();
    run(&mut s, "file.options", json!({"composeFont": given}));
    assert_eq!(s.prefs.compose_font, Some(montserrat()));
    run(&mut s, "file.options", json!({"composeFont": "georgia"}));
    assert_eq!(s.prefs.compose_font, Some(Built::Georgia.font()));
}

#[test]
fn a_saved_size_out_of_range_is_brought_into_it() {
    let mut saved = serde_json::to_value(crate::Prefs::default()).unwrap();
    saved["composeSize"] = json!(400);
    saved["autoLists"] = json!(false);
    let back: crate::Prefs = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!((back.compose_size, back.auto_lists), (Some(mailcraft_model::rich::MAX_SIZE), false));
    saved["composeSize"] = json!("big");
    let back: crate::Prefs = serde_json::from_value(saved).unwrap();
    assert_eq!((back.compose_size, back.auto_lists), (None, false));
}

/// Type `text` one character at a time, as the keyboard does.
fn keys(s: &mut Session, text: &str) {
    for c in text.chars() {
        run(s, "compose.type", json!({"text": c.to_string()}));
    }
}

fn look_at(s: &Session, at: usize) -> (Option<Font>, Option<u8>) {
    let style = s.compose.as_ref().unwrap().body.text().style_at(at);
    (style.font, style.size)
}

#[test]
fn the_messages_own_font_once_chosen_stays_as_the_owner_types_on() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    keys(&mut s, "ab");
    assert_eq!(look_at(&s, 2), (Some(montserrat()), Some(11)));
    run(&mut s, "format.font", json!({"value": null}));
    keys(&mut s, "cde");
    for at in 3..=5 {
        assert_eq!(look_at(&s, at), (None, Some(11)), "{at}");
    }
    run(&mut s, "format.clear", json!({}));
    keys(&mut s, "fg");
    for at in 6..=7 {
        assert_eq!(look_at(&s, at), (None, None), "{at}");
    }
}

#[test]
fn pasted_plain_text_takes_the_font_and_pasted_formatting_keeps_its_own() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"text": "plain"}));
    assert_eq!(look_at(&s, 3), (Some(montserrat()), Some(11)));
    run(&mut s, "edit.paste", json!({"html": "<span style=\"font-family:Georgia\">serif</span>"}));
    assert_eq!(look_at(&s, 8).0, Some(Built::Georgia.font()));
}

#[test]
fn pasted_plain_text_with_a_link_in_it_takes_the_font_too() {
    let mut s = session();
    run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "edit.paste", json!({"text": "Visit https://example.org today"}));
    let text = s.compose.as_ref().unwrap().body.text().clone();
    assert!(text.style_at(10).link.is_some(), "the address is still made a link");
    for at in [2, 10, 28] {
        assert_eq!(look_at(&s, at), (Some(montserrat()), Some(11)), "{at}");
    }
}

#[test]
fn changing_selected_text_leaves_the_font_for_what_is_typed_elsewhere() {
    for (command, params) in [("format.font", json!({"value": null, "from": 0, "to": 2})), ("format.clear", json!({"from": 0, "to": 2}))] {
        let mut s = session();
        run(&mut s, "file.options", json!({"composeFont": "Montserrat", "composeSize": 11}));
        run(&mut s, "mail.new", json!({}));
        run(&mut s, "compose.select", json!({"from": 0}));
        keys(&mut s, "abcd");
        run(&mut s, command, params);
        assert_eq!(look_at(&s, 1).0, None, "{command}");
        run(&mut s, "compose.select", json!({"from": 4}));
        keys(&mut s, "Z");
        assert_eq!(look_at(&s, 5), (Some(montserrat()), Some(11)), "{command}");
    }
}
