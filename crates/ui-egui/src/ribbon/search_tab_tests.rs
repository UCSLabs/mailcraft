// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Search tab: there while a search is in the box (in Mail), in front when a search starts,
//! Home again when it ends; its buttons narrow the search by its keywords (`ui.searchKeyword`).

use serde_json::json;

use super::{has_keyword, hit_id, tabs, with_keyword};
use crate::people_view::testing;

#[test]
fn a_keyword_is_added_once_and_taken_out_again() {
    assert_eq!(with_keyword("", "is:unread"), "is:unread");
    assert_eq!(with_keyword("roadmap", "is:unread"), "roadmap is:unread");
    assert_eq!(with_keyword("roadmap IS:UNREAD", "is:unread"), "roadmap");
    assert_eq!(with_keyword("roadmap IS:UNREAD is:unread", "is:unread"), "roadmap");
    assert!(has_keyword("roadmap Is:Unread", "is:unread") && !has_keyword("roadmap is:unreadish", "is:unread"));
    // A phrase of two words is one keyword.
    let week = "received:\"this week\"";
    let q = with_keyword("budget", week);
    assert!(has_keyword(&q, week));
    assert_eq!(with_keyword(&q, week), "budget");
    // From and Subject are typed after: they are always added.
    assert_eq!(with_keyword("from: ", "from:"), "from: from:");
    // Text of any kind is safe to work through.
    assert_eq!(with_keyword("Ünïcödé  ★  größe", "has:attachment"), "Ünïcödé ★ größe has:attachment");
}

#[test]
fn the_tab_comes_with_a_search_and_goes_with_it() {
    let mut w = testing::modern_window("view.mail");
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    w.run_steps(2);
    assert!(!tabs(w.state()).contains(&"Search"));
    w.state_mut().execute("view.search", json!({"query": "roadmap"})).unwrap();
    w.run_steps(3);
    assert!(tabs(w.state()).contains(&"Search"));
    assert_eq!(w.state().ui.tab, "Search", "in front once a search starts");
    assert!(w.state().hit.rect("ribbon", hit_id("searchUnread")).is_some(), "its buttons are in the ribbon");
    // A button narrows the search, and again takes it back out.
    w.state_mut().run("ui.searchKeyword", json!({"keyword": "is:unread"})).unwrap();
    assert_eq!(w.state().session.view.search, "roadmap is:unread");
    w.state_mut().run("ui.searchKeyword", json!({"keyword": "IS:UNREAD"})).unwrap();
    assert_eq!(w.state().session.view.search, "roadmap");
    assert!(w.state_mut().run("ui.searchKeyword", json!({"keyword": "is:everything"})).is_err());
    // Close Search: the search goes, and Home is in front again.
    w.state_mut().run("view.clearSearch", json!({})).unwrap();
    w.run_steps(3);
    assert!(!tabs(w.state()).contains(&"Search"));
    assert_eq!(w.state().ui.tab, "Home");
}

/// A keyword inside quotes is part of what is searched for, not the keyword: the button is off,
/// and adds the keyword without touching the quoted words.
#[test]
fn a_quoted_keyword_is_not_the_keyword() {
    let query = r#"subject:"notes is:unread today""#;
    assert!(!has_keyword(query, "is:unread"));
    assert_eq!(with_keyword(query, "is:unread"), r#"subject:"notes is:unread today" is:unread"#);
    assert_eq!(with_keyword(r#"subject:"a  b" is:unread"#, "is:unread"), r#"subject:"a  b""#);
    let escaped = r#"subject:"notes \" is:unread today""#;
    assert!(!has_keyword(escaped, "is:unread"));
    assert_eq!(with_keyword(escaped, "is:unread"), format!("{escaped} is:unread"));
    assert!(has_keyword("roadmap is:unread", "is:unread"));
}

#[test]
fn applying_a_refinement_closes_the_open_quote_first() {
    let query = r#"subject:"roadmap"#;
    assert_eq!(with_keyword(query, "is:unread"), r#"subject:"roadmap" is:unread"#);
    assert_eq!(with_keyword(r#"subject:"roadmap\"#, "is:unread"), r#"subject:"roadmap\\" is:unread"#);
    assert_eq!(with_keyword(r#"subject:"roadmap \" review"#, "is:unread"), r#"subject:"roadmap \" review" is:unread"#);
    assert_eq!(with_keyword(r#"is:unread subject:"roadmap"#, "is:unread"), query);
}

/// While the box has the keyboard (when it follows the engine's search only once it is left), a
/// keyword added from outside it is in the box too, the caret after it.
#[test]
fn a_keyword_added_while_typing_is_in_the_box() {
    let mut w = testing::modern_window("view.mail");
    w.state_mut().execute("view.search", json!({"query": "roadmap"})).unwrap();
    w.run_steps(3);
    w.ctx.memory_mut(|m| m.request_focus(crate::chrome::search_box_id()));
    w.run_steps(1);
    w.state_mut().run("ui.searchKeyword", json!({"keyword": "from:"})).unwrap();
    w.run_steps(3);
    assert_eq!(w.state().search_text, "roadmap from:");
    let state = egui::TextEdit::load_state(&w.ctx, crate::chrome::search_box_id()).expect("the box's state");
    let caret = state.cursor.char_range().map(|r| r.primary.index.0);
    assert_eq!(caret, Some("roadmap from:".chars().count()));
    w.input_mut().events.push(egui::Event::Text("maya".into()));
    w.run_steps(2);
    assert_eq!(w.state().session.view.search, "roadmap from:maya");
}

/// A search with no room left for a filter is refused the filter rather than cut short, and the
/// answer is the search as the engine has it.
#[test]
fn a_filter_that_does_not_fit_is_refused() {
    let mut w = testing::modern_window("view.mail");
    let long = "a".repeat(crate::ribbon::SEARCH_MAX_CHARS - 3);
    w.state_mut().execute("view.search", json!({"query": long})).unwrap();
    assert!(w.state_mut().run("ui.searchKeyword", json!({"keyword": "is:unread"})).is_err());
    assert_eq!(w.state().session.view.search, long, "the search as it was");
    w.state_mut().execute("view.search", json!({"query": "roadmap"})).unwrap();
    let answer = w.state_mut().run("ui.searchKeyword", json!({"keyword": "is:unread"})).unwrap();
    assert_eq!(answer["query"].as_str(), Some(w.state().session.view.search.as_str()));
}

#[test]
fn no_search_tab_outside_mail() {
    let mut w = testing::modern_window("view.mail");
    w.state_mut().execute("view.search", json!({"query": "roadmap"})).unwrap();
    w.state_mut().execute("view.calendar", json!({})).unwrap();
    w.run_steps(3);
    assert!(!tabs(w.state()).contains(&"Search"));
    assert_ne!(w.state().ui.tab, "Search");
}

#[test]
fn the_scopes_and_their_tips_are_in_the_catalogue() {
    let pot = include_str!("../../../i18n/po/messages.pot");
    for text in ["Subfolders", "Search the folder in view and the folders in it", "Search the folder in view"] {
        assert!(pot.lines().any(|l| l.trim_end() == format!("msgid \"{text}\"")), "{text}");
    }
}
