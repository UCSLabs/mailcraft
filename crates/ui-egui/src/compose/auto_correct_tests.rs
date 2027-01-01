// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Autocorrect at the keyboard: in the message's text, in the Subject, from the menu of a
//! misspelt word, in a table's cells, and the list in File › Options.

use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable as _;
use mailcraft_model::auto_correct::List;
use mailcraft_spell::HostChecker;
use serde_json::json;

use super::editor;
use super::tests::{Window, app, in_the_subject, key, key_with, plain, signature_page, type_in, window, writing};
use crate::Services;

/// Without what the list has to start with.
fn bare(mut h: Window) -> Window {
    h.state_mut().session.prefs.auto_correct_list = List::empty();
    h
}

fn have(h: &mut Window, replace: &str, with: &str) {
    h.state_mut().execute("autoCorrect.set", json!({"replace": replace, "with": with})).unwrap();
}

/// A key at a time, as fingers type.
fn keys(h: &mut Window, text: &str) {
    for c in text.chars() {
        type_in(h, &c.to_string());
    }
}

fn subject(h: &Window) -> String {
    h.state().session.compose.as_ref().unwrap().subject.clone()
}

#[test]
fn in_the_text_a_word_is_replaced_and_ctrl_z_puts_it_back() {
    let mut h = bare(writing());
    keys(&mut h, "teh cat ");
    assert_eq!(plain(&h), "Teh cat ", "an empty list");
    have(&mut h, "teh", "the");
    keys(&mut h, "adn teh, ");
    assert_eq!(plain(&h), "Teh cat adn the, ");
    keys(&mut h, "teh");
    key(&mut h, Key::Enter);
    assert_eq!(plain(&h), "Teh cat adn the, the\n");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(plain(&h), "Teh cat adn the, teh\n");
    keys(&mut h, "x ");
    assert_eq!(plain(&h), "Teh cat adn the, teh\nX ");
    keys(&mut h, "teh");
    key(&mut h, Key::Tab);
    assert_eq!(plain(&h), "Teh cat adn the, teh\nX the\t");
}

#[test]
fn in_the_text_an_input_method_and_a_paste() {
    let mut h = writing();
    have(&mut h, "teh", "the");
    // Composed, then committed and ended.
    h.event(Event::Ime(egui::ImeEvent::Preedit { text: "teh".into(), active_range_chars: None }));
    h.run_steps(2);
    assert_eq!(plain(&h), "");
    h.event(Event::Ime(egui::ImeEvent::Commit("teh".into())));
    h.run_steps(2);
    keys(&mut h, ".");
    assert_eq!(plain(&h), "the.");
    h.event(Event::Paste(" teh".into()));
    h.run_steps(2);
    keys(&mut h, " ");
    assert_eq!(plain(&h), "the. teh ");
}

#[test]
fn in_the_subject_a_word_is_replaced_and_ctrl_z_puts_it_back() {
    let mut h = in_the_subject();
    have(&mut h, "teh", "the");
    have(&mut h, "omw", "on my way");
    keys(&mut h, "teh plan, omw ");
    assert_eq!(subject(&h), "the plan, on my way ");
    // The caret is after what went in.
    keys(&mut h, "x");
    assert_eq!(subject(&h), "the plan, on my way x");
    key(&mut h, Key::Backspace);
    keys(&mut h, "teh ");
    assert_eq!(subject(&h), "the plan, on my way the ");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(subject(&h), "the plan, on my way teh ");
    keys(&mut h, "x ");
    assert_eq!(subject(&h), "the plan, on my way teh x ", "not again");
}

#[test]
fn in_the_subject_not_in_an_address_nor_what_was_pasted() {
    let mut h = in_the_subject();
    have(&mut h, "teh", "the");
    keys(&mut h, "teh.example teh. ");
    assert_eq!(subject(&h), "teh.example the. ");
    h.event(Event::Paste("teh".into()));
    h.run_steps(2);
    keys(&mut h, " ");
    assert_eq!(subject(&h), "teh.example the. teh ");
    // Back to the start, by keys: what stands there is not typed text.
    key(&mut h, Key::Home);
    keys(&mut h, "teh ");
    assert_eq!(subject(&h), "the teh.example the. teh ");
}

#[test]
fn in_the_subject_several_keys_in_one_frame() {
    let mut h = in_the_subject();
    have(&mut h, "teh", "the");
    for c in "teh cat, teh.example teh ".chars() {
        h.event(Event::Text(c.to_string()));
    }
    h.run_steps(2);
    assert_eq!(subject(&h), "the cat, teh.example the ");
}

#[test]
fn leaving_the_subject_ends_its_last_word() {
    let mut h = in_the_subject();
    have(&mut h, "teh", "the");
    keys(&mut h, "see teh");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    assert_eq!(subject(&h), "see the");
    assert!(editor::has_focus(&h.ctx));
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(subject(&h), "see teh");
    h.run_steps(3);
    assert_eq!(subject(&h), "see teh");
}

#[test]
fn switched_off_nothing_is_replaced() {
    let mut h = in_the_subject();
    have(&mut h, "teh", "the");
    h.state_mut().execute("file.options", json!({"autoCorrect": false})).unwrap();
    keys(&mut h, "teh ");
    assert_eq!(subject(&h), "teh ");
}

/// "jhon" and "teh" are wrong however they are written, and "john" without its capital.
struct Marker;

impl HostChecker for Marker {
    fn locales(&self) -> Vec<String> {
        vec!["en-US".to_string()]
    }

    fn check(&self, _locale: &str, text: &str) -> Option<Vec<std::ops::Range<usize>>> {
        let wrong = |w: &str| ["jhon", "teh"].contains(&w.to_lowercase().as_str()) || w == "john";
        let mut at = 0;
        Some(
            text.split(' ')
                .filter_map(|w| {
                    let from = at;
                    at += w.chars().count() + 1;
                    wrong(w).then_some(from..from + w.chars().count())
                })
                .collect(),
        )
    }

    fn suggest(&self, _locale: &str, word: &str) -> Vec<String> {
        vec![if word.eq_ignore_ascii_case("jhon") { "John".into() } else { "The".into() }]
    }
}

#[test]
fn a_misspelt_word_is_corrected_from_now_on() {
    let mut a = app();
    a.services = Services { spelling: Some(Box::new(Marker)), ..Default::default() };
    a.ctx = Some(egui::Context::default());
    a.session.prefs.auto_correct_list = List::empty();
    crate::auto_correct::always(&mut a, "Teh", "The");
    crate::auto_correct::always(&mut a, "Jhon", "John");
    crate::auto_correct::always(&mut a, "wierd", "weird");
    crate::auto_correct::always(&mut a, "\u{130}stabul", "\u{130}stanbul");
    let list = &a.session.prefs.auto_correct_list;
    let pairs: Vec<_> = list.iter().map(|e| (e.replace.as_str(), e.with.as_str())).collect();
    assert_eq!(pairs, [("istabul", "istanbul"), ("jhon", "John"), ("teh", "the"), ("wierd", "weird")]);
}

#[test]
fn the_menu_of_a_misspelt_word_adds_to_the_list() {
    let mut a = app();
    a.services = Services { spelling: Some(Box::new(Marker)), ..Default::default() };
    a.execute("mail.new", json!({})).unwrap();
    a.execute("compose.set", json!({"body": "Jhon came."})).unwrap();
    let mut h = window(a);
    let body = h.state().hit.rect("composeBody", 0).unwrap();
    let pos = body.min + egui::vec2(17.0, 9.0);
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
    let word = |h: &Window| h.query_all_by_label("John").count();
    let before = word(&h);
    h.get_by_label_contains("Always correct to").click();
    h.run_steps(3);
    assert_eq!(word(&h), before + 1, "the same suggestions, a level down");
    h.query_all_by_label("John").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(plain(&h), "John came.");
    let list = &h.state().session.prefs.auto_correct_list;
    assert_eq!(list.iter().filter(|e| !e.starter).map(|e| (e.replace.as_str(), e.with.as_str())).collect::<Vec<_>>(), [("jhon", "John")]);
}

/// A key costs the same in a long message, with a full list.
#[test]
fn a_long_message_and_a_full_list_cost_a_key_nothing() {
    let mut full = List::empty();
    for i in 0..mailcraft_model::auto_correct::MAX_ENTRIES {
        full.set(&format!("w{i}x"), "word").unwrap();
    }
    let lists = [List::empty(), full];
    let long = "a line of a long message, with some words in it\n".repeat(4000);
    // (The best of several goes each, by turns: the computer has other work too.)
    let mut took = [std::time::Duration::MAX; 2];
    for _ in 0..4 {
        for (took, list) in took.iter_mut().zip(&lists) {
            let mut a = app();
            a.session.prefs.auto_correct_list = list.clone();
            a.execute("mail.new", json!({})).unwrap();
            a.execute("compose.set", json!({"body": long})).unwrap();
            a.execute("compose.select", json!({"from": 0})).unwrap();
            let started = std::time::Instant::now();
            for _ in 0..20 {
                for c in ["w", "7", "0", "y", " "] {
                    a.execute("compose.type", json!({"text": c, "autoCorrect": true})).unwrap();
                }
            }
            *took = (*took).min(started.elapsed());
        }
    }
    println!("100 keys: {:?} with an empty list, {:?} with a full one", took[0], took[1]);
    // (Room for a busy computer: what it guards against is work that grows with the message.)
    assert!(took[1] < took[0] * 2 + std::time::Duration::from_millis(100), "{took:?}");
}

#[test]
fn the_list_in_the_options() {
    let mut h = bare(window(app()));
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Replace text as you type").is_some(), "the switch is there with an empty list");
    have(&mut h, "teh", "the");
    have(&mut h, "adn", "and");
    h.run_steps(3);
    for text in ["teh", "the", "adn", "and"] {
        assert!(h.query_by_label(text).is_some(), "{text}");
    }
    h.get_by_label("Replace text as you type").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Replace text as you type").click();
    h.run_steps(3);
    assert!(!h.state().session.prefs.auto_correct);
}

/// A long list, as the one there is to start with, is folded, and every row fits a narrow window.
#[test]
fn a_long_list_in_the_options_is_folded() {
    let mut h = window(app());
    h.set_size(egui::vec2(760.0, 2400.0));
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("teh").is_none() && h.query_by_label("abotu").is_none());
    let count = h.state().session.prefs.auto_correct_list.len();
    h.get_by_label(&format!("{count} entries")).click();
    h.run_steps(20);
    assert!(h.query_by_label("abotu").is_some());
    let right = h.query_all_by_label("Remove").map(|n| n.rect().max.x).fold(0.0, f32::max);
    assert!(right > 0.0 && right <= 760.0, "{right}");
}

#[test]
fn an_entry_is_added_in_the_options() {
    let mut h = bare(window(app()));
    h.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    h.run_steps(3);
    h.get_by_label("Replace text as you type").scroll_to_me();
    h.run_steps(3);
    let click = |h: &mut Window, name: &str| {
        let pos = h.state().hit.rect(name, 0).unwrap().center();
        h.event(Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        h.run_steps(2);
    };
    click(&mut h, "optionAutoCorrectReplace");
    type_in(&mut h, "omw");
    click(&mut h, "optionAutoCorrectWith");
    type_in(&mut h, "on my way");
    key(&mut h, Key::Enter);
    h.run_steps(2);
    let list = |h: &Window| h.state().session.prefs.auto_correct_list.to_text();
    assert_eq!(list(&h), "omw\ton my way\n");
    // The keyboard is back in the first field, for the next one.
    type_in(&mut h, "adn");
    key(&mut h, Key::Tab);
    type_in(&mut h, "and");
    click(&mut h, "optionAutoCorrectAdd");
    assert_eq!(list(&h), "adn\tand\nomw\ton my way\n");
    // Changed in the same two fields, then taken out.
    h.query_all_by_label("Change").next().unwrap().click();
    h.run_steps(3);
    click(&mut h, "optionAutoCorrectReplace");
    key(&mut h, Key::End);
    type_in(&mut h, "n");
    click(&mut h, "optionAutoCorrectAdd");
    assert_eq!(list(&h), "adnn\tand\nomw\ton my way\n");
    h.query_all_by_label("Remove").next().unwrap().click();
    h.run_steps(3);
    assert_eq!(list(&h), "omw\ton my way\n");
}

#[test]
fn what_there_is_to_start_with_goes_by_the_message_s_language() {
    let mut h = writing();
    keys(&mut h, "teh ");
    assert_eq!(plain(&h), "The ");
    let language = editor::id(h.state()).with("spelling-language");
    h.ctx.data_mut(|d| d.insert_temp(language, "de-DE".to_string()));
    keys(&mut h, "waht ");
    assert_eq!(plain(&h), "The waht ");
    let mut h = in_the_subject();
    keys(&mut h, "teh ");
    let language = editor::id(h.state()).with("spelling-language");
    h.ctx.data_mut(|d| d.insert_temp(language, "de-DE".to_string()));
    keys(&mut h, "waht ");
    assert_eq!(subject(&h), "the waht ");
}

fn cell(h: &Window, row: usize, cell: usize) -> String {
    let body = &h.state().session.compose.as_ref().unwrap().body;
    let mut tables = body.text().paragraphs().iter().flat_map(|p| &p.runs).filter_map(|r| r.table.as_deref());
    tables.next().unwrap().cell_text(row, cell).unwrap()
}

/// The keyboard in the last cell of the first row, which is empty, of a table of two rows.
fn in_a_cell(html: &'static str) -> Window {
    struct Clipboard(&'static str);
    impl crate::RichClipboard for Clipboard {
        fn put(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn html(&self) -> Option<String> {
            Some(self.0.to_string())
        }
    }
    let mut a = app();
    a.services.clipboard = Some(Box::new(Clipboard(html)));
    a.execute("mail.new", json!({"to": "test@example.org", "subject": "Grid"})).unwrap();
    a.want_body_focus();
    let mut h = window(a);
    h.event(Event::Paste("Quantity\t".into()));
    h.run_steps(2);
    press(&mut h, egui::vec2(20.0, 10.0));
    key(&mut h, Key::Tab);
    h.run_steps(3);
    h
}

/// A click at `at` from the corner of the body.
fn press(h: &mut Window, at: egui::Vec2) {
    let pos = h.state().hit.rect("composeBody", 0).unwrap().min + at;
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

const GRID: &str = "<table><tr><td>Quantity</td><td></td></tr><tr><td>Price</td><td>12,30</td></tr></table>";

#[test]
fn in_a_cell_a_word_is_replaced_and_ctrl_z_puts_it_back() {
    let mut h = in_a_cell(GRID);
    have(&mut h, "omw", "on my way");
    keys(&mut h, "teh plan, omw ");
    assert_eq!(cell(&h, 0, 1), "the plan, on my way ");
    // The caret is after what went in.
    keys(&mut h, "x");
    assert_eq!(cell(&h, 0, 1), "the plan, on my way x");
    // The message's undo: what was typed after it, then the replacement alone.
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(cell(&h, 0, 1), "the plan, on my way ");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(cell(&h, 0, 1), "the plan, omw ");
    keys(&mut h, "y ");
    assert_eq!(cell(&h, 0, 1), "the plan, omw y ", "not again");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(cell(&h, 0, 1), "the ");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(cell(&h, 0, 1), "teh ");
}

#[test]
fn in_a_cell_undo_puts_the_caret_after_what_was_typed() {
    let mut h = in_a_cell(GRID);
    have(&mut h, "omw", "on my way");
    keys(&mut h, "tail");
    key(&mut h, Key::Home);
    keys(&mut h, "omw ");
    assert_eq!(cell(&h, 0, 1), "on my way tail");
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    keys(&mut h, "x");
    assert_eq!(cell(&h, 0, 1), "omw xtail");
}

/// The same for a word that leaving the cell ended, once the cell is come back to.
#[test]
fn undo_back_in_a_cell_puts_the_caret_after_what_was_typed() {
    let mut h = in_a_cell(GRID);
    have(&mut h, "abcde", "x");
    keys(&mut h, "abcde");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    assert_eq!(cell(&h, 0, 1), "x");
    key_with(&mut h, Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    key_with(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(cell(&h, 0, 1), "abcde");
    keys(&mut h, "!");
    assert_eq!(cell(&h, 0, 1), "abcde!");
}

#[test]
fn in_a_cell_not_in_an_address_a_link_nor_what_was_pasted() {
    let mut h = in_a_cell(GRID);
    keys(&mut h, "teh.example teh. ");
    assert_eq!(cell(&h, 0, 1), "teh.example the. ");
    h.event(Event::Paste("teh".into()));
    h.run_steps(2);
    keys(&mut h, " ");
    assert_eq!(cell(&h, 0, 1), "teh.example the. teh ");
    let mut h = in_a_cell("<table><tr><td>Quantity</td><td><a href=\"https://example.org/\">ab</a></td></tr></table>");
    key(&mut h, Key::Home);
    key(&mut h, Key::ArrowRight);
    keys(&mut h, " teh ");
    assert_eq!(cell(&h, 0, 1), "a teh b");
}

#[test]
fn a_line_end_in_a_cell_and_leaving_it_end_a_word() {
    let mut h = in_a_cell(GRID);
    keys(&mut h, "teh");
    key(&mut h, Key::Enter);
    assert_eq!(cell(&h, 0, 1), "the\n");
    keys(&mut h, "waht");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    assert_eq!(cell(&h, 0, 1), "the\nwhat");
    // By a click in another cell, and by one in the same, which leaves nothing.
    key(&mut h, Key::End);
    keys(&mut h, " teh");
    assert_eq!(cell(&h, 1, 0), "Price teh");
    press(&mut h, egui::vec2(20.0, 10.0));
    assert_eq!(cell(&h, 1, 0), "Price the");
    key(&mut h, Key::End);
    keys(&mut h, " teh");
    press(&mut h, egui::vec2(12.0, 10.0));
    assert_eq!(cell(&h, 0, 0), "Quantity teh");
    // One step of the message's undo.
    h.state_mut().execute("compose.undo", json!({})).unwrap();
    assert_eq!((cell(&h, 0, 0), cell(&h, 1, 0)), ("Quantity".into(), "Price the".into()));
    h.state_mut().execute("compose.undo", json!({})).unwrap();
    assert_eq!(cell(&h, 1, 0), "Price teh");
}

#[test]
fn what_a_command_puts_in_a_cell_stays() {
    let mut h = in_a_cell(GRID);
    let at = h.state().session.compose.as_ref().unwrap().body.selection().start();
    h.state_mut().execute("compose.setTableCell", json!({"at": at, "row": 0, "cell": 1, "text": "teh teh"})).unwrap();
    h.run_steps(2);
    key(&mut h, Key::End);
    keys(&mut h, " ");
    key(&mut h, Key::Tab);
    assert_eq!(cell(&h, 0, 1), "teh teh ");
}

#[test]
fn in_the_text_several_words_from_an_input_method() {
    let mut h = writing();
    h.event(Event::Ime(egui::ImeEvent::Commit("teh cat, teh ".into())));
    h.run_steps(2);
    assert_eq!(plain(&h), "the cat, the ");
}

/// What stands after the caret already makes an address of the word, as if it were typed.
#[test]
fn before_the_end_of_an_address_nothing_is_replaced() {
    let mut h = in_the_subject();
    keys(&mut h, "example");
    key(&mut h, Key::Home);
    keys(&mut h, "teh.");
    assert_eq!(subject(&h), "teh.example");
    key(&mut h, Key::Home);
    keys(&mut h, "teh ");
    assert_eq!(subject(&h), "the teh.example");
    let mut h = in_a_cell(GRID);
    keys(&mut h, "example");
    key(&mut h, Key::Home);
    keys(&mut h, "teh:");
    assert_eq!(cell(&h, 0, 1), "teh:example");
}

/// A spelling checker of two languages that finds nothing wrong.
struct Languages;

impl HostChecker for Languages {
    fn locales(&self) -> Vec<String> {
        vec!["en-US".to_string(), "de-DE".to_string()]
    }

    fn check(&self, _: &str, _: &str) -> Option<Vec<std::ops::Range<usize>>> {
        Some(Vec::new())
    }

    fn suggest(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// A signature is written in the language that is the default, whatever the message behind it is in.
#[test]
fn a_signature_goes_by_its_own_language() {
    let typed = |default: &str, message: &str| {
        let mut h = signature_page();
        h.state_mut().services.spelling = Some(Box::new(Languages));
        h.state_mut().ui.spelling_language = default.to_string();
        let language = editor::id(h.state()).with("spelling-language");
        h.ctx.data_mut(|d| d.insert_temp(language, message.to_string()));
        let pos = h.state().hit.rect("signatureBody", 0).unwrap().min + egui::vec2(1.0, 8.0);
        h.event(Event::PointerMoved(pos));
        h.step();
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        h.run_steps(1);
        // (A table in it asks for the language here.)
        assert_eq!(crate::auto_correct::language(h.state(), &h.ctx), default);
        keys(&mut h, "teh ");
        h.state().session.signature_edit.as_ref().unwrap().body.plain()
    };
    assert_eq!(typed("de-DE", ""), "teh Avery Quinn\nLumen Studio");
    assert_eq!(typed("de-DE", "en-US"), "teh Avery Quinn\nLumen Studio");
    assert_eq!(typed("en-US", "de-DE"), "the Avery Quinn\nLumen Studio");
}

/// The tables of an original made text of the message are somebody else's too.
#[test]
fn in_a_cell_of_the_quoted_original_nothing_is_replaced() {
    let mut a = app();
    let (account, folder) = (a.session.mailbox.accounts[0].id, a.session.mailbox.inbox().unwrap());
    let html = "<table><tr><td>Quantity</td><td>Price</td></tr></table>";
    let m = mailcraft_model::Message {
        account,
        folder,
        from: mailcraft_model::Address::new("Rowan Vale", "rowan@example.org"),
        subject: "Grid".into(),
        body: mailcraft_model::Body { text: "Quantity Price".into(), html: Some(html.into()) },
        ..Default::default()
    };
    let id = a.session.mailbox.add_message(m).unwrap();
    a.execute("mail.reply", json!({"id": id})).unwrap();
    a.execute("compose.editQuote", json!({})).unwrap();
    let mut h = window(a);
    let in_a_table = |h: &Window| {
        let body = &h.state().session.compose.as_ref().unwrap().body;
        !body.selection().is_empty() && body.text().table_at(body.selection().start()).is_some()
    };
    // (Down the text, to its first cell.)
    for y in (10u8..250).step_by(10) {
        if !in_a_table(&h) {
            press(&mut h, egui::vec2(20.0, f32::from(y)));
        }
    }
    assert!(in_a_table(&h));
    key(&mut h, Key::End);
    keys(&mut h, " teh cat teh");
    assert_eq!(cell(&h, 0, 0), "Quantity teh cat teh");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    assert_eq!(cell(&h, 0, 0), "Quantity teh cat teh", "nor when it is left");
}

/// Words put in at once, as typed, once they were replaced and undone; the caret is after them.
const AT_ONCE: [(&str, &str); 3] = [("teh cat", "the cat"), ("teh cat, teh dog", "the cat, the dog"), ("teh teh.x", "the teh.x")];

fn commit(h: &mut Window, text: &str) {
    h.event(Event::Ime(egui::ImeEvent::Commit(text.into())));
    h.run_steps(2);
}

#[test]
fn in_the_subject_undo_gives_back_all_that_was_put_in_at_once() {
    for (typed, corrected) in AT_ONCE {
        let mut h = in_the_subject();
        commit(&mut h, typed);
        assert_eq!(subject(&h), corrected);
        key_with(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(subject(&h), typed);
        keys(&mut h, "x");
        assert_eq!(subject(&h), format!("{typed}x"));
    }
}

#[test]
fn in_a_cell_undo_gives_back_all_that_was_put_in_at_once() {
    for (typed, corrected) in AT_ONCE {
        let mut h = in_a_cell(GRID);
        commit(&mut h, typed);
        assert_eq!(cell(&h, 0, 1), corrected);
        key_with(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(cell(&h, 0, 1), typed);
        keys(&mut h, "x");
        assert_eq!(cell(&h, 0, 1), format!("{typed}x"));
        key_with(&mut h, Modifiers::COMMAND, Key::Z);
        key_with(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(cell(&h, 0, 1), "");
    }
}

/// Back in a box whose last word was replaced as it was left, the caret is after what went in.
#[test]
fn a_box_left_with_a_replacement_has_its_caret_after_it() {
    let mut h = in_a_cell(GRID);
    have(&mut h, "omw", "on my way");
    keys(&mut h, "omw");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    key_with(&mut h, Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    keys(&mut h, "x");
    assert_eq!(cell(&h, 0, 1), "on my wayx");
    let mut h = in_the_subject();
    have(&mut h, "omw", "on my way");
    let id = h.ctx.memory(|m| m.focused()).unwrap();
    keys(&mut h, "omw");
    key(&mut h, Key::Tab);
    h.run_steps(3);
    assert_eq!(subject(&h), "on my way");
    h.ctx.memory_mut(|m| m.request_focus(id));
    h.run_steps(3);
    keys(&mut h, "x");
    assert_eq!(subject(&h), "on my wayx");
}
