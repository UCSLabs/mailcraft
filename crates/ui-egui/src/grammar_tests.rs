// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::mpsc::channel;

use super::*;
use mailcraft_engine::{ComposeMode, Session, sample};
use mailcraft_model::{RichText, rich::RichBody};

#[test]
fn dictionary_locales_are_converted_to_language_tool_tags() {
    assert_eq!(language_tag(Some("en_GB")), "en-GB");
    assert_eq!(language_tag(Some("en_AU_X_LOCAL")), "en-AU");
    assert_eq!(language_tag(Some(crate::spelling::EN_US_TAG)), "en-US");
    assert_eq!(language_tag(None), "auto");
}

fn input(text: &str) -> Input {
    Input { language: "en-GB".into(), text: text.into(), revision: (0, 0) }
}

#[test]
fn edits_retire_an_answer_even_if_the_replacement_words_are_still_present() {
    let mut state = State::default();
    let (tx, rx) = channel();
    state.update(Some(input("we is here")), 0.0);
    state.pending = Some(rx);
    tx.send(Ok(vec![Issue { chars: 3..5, style: false, message: "Agreement".into(), suggestions: vec!["are".into()] }])).unwrap();
    let mut edited = input("we is here");
    edited.revision = (2, 1);
    state.update(Some(edited), 2.0);
    state.receive(2.0);
    assert!(state.marks.is_empty());
    assert!(!state.complete);
}

#[test]
fn a_check_retains_the_expected_characters_for_atomic_replacement() {
    let issue = Issue { chars: 2..4, style: false, message: String::new(), suggestions: Vec::new() };
    assert_eq!(mark("\u{1F642} is", issue).unwrap().words, "is");
}

#[test]
fn checking_requires_opt_in_and_excludes_signatures_and_inline_originals() {
    let old: crate::UiState = serde_json::from_str("{}").unwrap();
    let malformed: crate::UiState = serde_json::from_str(r#"{"checkGrammarAsYouType":"yes"}"#).unwrap();
    assert!(!old.check_grammar_as_you_type && !malformed.check_grammar_as_you_type);
    let services = crate::Services { spelling: Some(Box::new(crate::spelling::BundledChecker)), ..Default::default() };
    let mut app = MailApp::new(Session::at(sample::mailbox(0, 0), 0, 0), services);
    app.run("mail.new", json!({})).unwrap();
    let compose = app.session.compose.as_mut().unwrap();
    let mut rich = RichText::from_plain("We is here.");
    rich.put_signature(&RichText::from_plain("Confidential signature"), rich.len()).unwrap();
    compose.body = RichBody::new(rich);
    let ctx = Context::default();
    assert!(super::input(&app, &ctx).is_none());
    app.ui.check_grammar_as_you_type = true;
    assert_eq!(super::input(&app, &ctx).unwrap().text.trim(), "We is here.");
    assert_eq!(super::input(&app, &ctx).unwrap().language, "en-US");
    let compose = app.session.compose.as_mut().unwrap();
    compose.mode = ComposeMode::Reply;
    compose.body = RichBody::from_plain("We is here.\n\n-----Original Message-----\nPrivate quoted text");
    assert!(super::input(&app, &ctx).is_none());
    app.session.compose.as_mut().unwrap().quote = Some(mailcraft_engine::Quote { text: "Private quoted text".into(), ..Default::default() });
    app.session.compose.as_mut().unwrap().body = RichBody::from_plain("We is here.");
    assert_eq!(super::input(&app, &ctx).unwrap().text, "We is here.");
}

#[test]
fn a_menu_suggestion_cannot_replace_text_edited_since_the_check() {
    let mut app = MailApp::new(Session::at(sample::mailbox(0, 0), 0, 0), crate::Services::default());
    app.run("mail.new", json!({})).unwrap();
    let mark = mark("We is here.", Issue { chars: 3..5, style: false, message: String::new(), suggestions: vec!["are".into()] }).unwrap();
    app.session.compose.as_mut().unwrap().body = RichBody::from_plain("We go here.");
    mark.apply(&mut app, "are".into());
    assert_eq!(app.session.compose.as_ref().unwrap().body.plain(), "We go here.");
}
