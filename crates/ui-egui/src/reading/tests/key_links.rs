// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The links of a message by keyboard and for a screen reader (#3518).
//!
//! The people and hosts are invented.

use egui::Key;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

const OFFER: &str = "https://shop.example/offer?id=7&utm_source=letter";
const CLEAN: &str = "https://shop.example/offer?id=7";

/// A window with a message of four links, the last far below what is in view, and one that
/// nothing may open.
fn open() -> (Window, u64) {
    let mut m = web_message(0, "offers@shop.example", "Offer", &[]);
    m.body.html = Some(format!(
        "<p>Now: <a href=\"{}\">See the <b>whole</b> offer</a> or <a href=\"https://other.example/\">https://bank.example/</a></p>\
         <p><a href=\"javascript:alert(1)\">Nothing</a></p>\
         <p><a href=\"https://shop.example/map\"><img src=\"https://shop.example/m.png\" width=60 height=40 alt=\"A map\"></a></p>{}\
         <p><a href=\"mailto:help@shop.example\">Write to us</a></p>",
        OFFER.replace('&', "&amp;"),
        "<p>More text.</p>".repeat(80)
    ));
    let (app, ids) = app_with(vec![m]);
    let mut harness = window(app, (1280.0, 800.0));
    select(&mut harness, ids[0]);
    (harness, ids[0])
}

/// Presses `key` and lets it go, and what that asked to be opened.
fn press(harness: &mut Window, key: Key, modifiers: egui::Modifiers) -> Vec<String> {
    let mut asked = Vec::new();
    for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
        harness.event(egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers });
        harness.step();
        asked.extend(harness.output().platform_output.commands.iter().filter_map(|c| match c {
            egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        }));
        if pressed && key == Key::Tab {
            harness.event(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            harness.step();
            break;
        }
    }
    harness.run_steps(3);
    asked
}

fn focused(harness: &Window, link: &str) -> bool {
    harness.get_by_role_and_label(egui::Role::Link, link).accesskit_node().is_focused()
}

/// Tab until `link` has the keyboard.
fn tab_to(harness: &mut Window, link: &str) {
    for _ in 0..200 {
        if focused(harness, link) {
            return;
        }
        press(harness, Key::Tab, egui::Modifiers::NONE);
    }
    panic!("Tab never came to {link}");
}

#[test]
fn tab_goes_from_link_to_link_and_enter_opens_the_one_with_the_keyboard() {
    let (mut harness, _) = open();
    tab_to(&mut harness, "See the whole offer");
    // Where it leads is said as under the pointer; it opens once, without its codes.
    assert!(says(&harness, "Goes to shop.example") && says(&harness, "Tracking codes removed"));
    let windows = harness.state().windows.messages();
    assert_eq!(press(&mut harness, Key::Enter, egui::Modifiers::NONE), [CLEAN]);
    assert_eq!(harness.state().windows.messages(), windows, "Enter is the link's, not the message list's");
    for (link, opens) in
        [("https://bank.example/", "https://other.example/"), ("A map", "https://shop.example/map"), ("Write to us", "mailto:help@shop.example")]
    {
        press(&mut harness, Key::Tab, egui::Modifiers::NONE);
        assert!(focused(&harness, link), "{link}");
        assert_eq!(says(&harness, "This link goes somewhere other than its text says."), link.starts_with("https"), "{link}");
        assert_eq!(press(&mut harness, Key::Enter, egui::Modifiers::NONE), [opens]);
    }
    // The last was out of view, and came into it.
    let last = harness.get_by_role_and_label(egui::Role::Link, "Write to us").rect();
    assert!(last.min.y > 100.0 && last.max.y < 800.0, "{last:?}");
    press(&mut harness, Key::Tab, egui::Modifiers::SHIFT);
    assert!(focused(&harness, "A map"));
    assert!(harness.query_by_role_and_label(egui::Role::Link, "Nothing").is_none(), "what can't be opened is no stop");
}

#[test]
fn a_screen_reader_is_told_the_link_and_where_it_leads_and_can_open_it() {
    let (mut harness, _) = open();
    let node = harness.get_by_role_and_label(egui::Role::Link, "https://bank.example/");
    let said = node.accesskit_node().data().description().unwrap_or_default().to_string();
    assert!(said.contains("This link goes somewhere other than its text says.") && said.contains("Goes to other.example"), "{said}");
    node.click_accesskit();
    harness.step();
    let asked = &harness.output().platform_output.commands;
    assert!(matches!(asked.as_slice(), [egui::OutputCommand::OpenUrl(open)] if open.url == "https://other.example/"), "{asked:?}");
}

#[test]
fn the_menu_key_opens_the_links_menu_and_the_link_has_the_keyboard_again_after() {
    let (mut harness, _) = open();
    for (key, modifiers) in [(Key::F10, egui::Modifiers::SHIFT), (Key::Menu, egui::Modifiers::NONE)] {
        tab_to(&mut harness, "See the whole offer");
        press(&mut harness, key, modifiers);
        assert!(harness.query_by_label("Copy Original Link").is_some());
        // The first item has the keyboard: Enter copies the address, without its codes.
        harness.event(egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        let mut asked = Vec::new();
        for _ in 0..3 {
            harness.step();
            asked.extend(harness.output().platform_output.commands.iter().cloned());
        }
        // (And that alone: the Enter that chose it doesn't open the link too.)
        assert!(matches!(asked.as_slice(), [egui::OutputCommand::CopyText(text)] if text == CLEAN), "{asked:?}");
        harness.event(egui::Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
        harness.run_steps(3);
        assert!(harness.query_by_label("Copy Original Link").is_none());
        assert!(focused(&harness, "See the whole offer"));
    }
    // One without codes has only its address to copy.
    tab_to(&mut harness, "Write to us");
    press(&mut harness, Key::F10, egui::Modifiers::SHIFT);
    assert!(harness.query_by_label("Copy Link Address").is_some() && harness.query_by_label("Copy Original Link").is_none());
}

/// A link far down a paragraph taller than the pane comes into view itself, not the paragraph's
/// beginning.
#[test]
fn a_link_low_in_a_long_paragraph_is_scrolled_to() {
    let mut m = web_message(0, "offers@shop.example", "Offer", &[]);
    m.body.html = Some(format!(
        "<p><a href=\"https://shop.example/first\">First</a></p>{}<p>{} <a href=\"https://shop.example/low\">Low down</a></p>{}",
        "<p>More text.</p>".repeat(40),
        "word ".repeat(700),
        "<p>More text.</p>".repeat(40)
    ));
    let (app, ids) = app_with(vec![m]);
    let mut harness = window(app, (900.0, 500.0));
    select(&mut harness, ids[0]);
    tab_to(&mut harness, "First");
    press(&mut harness, Key::Tab, egui::Modifiers::NONE);
    assert!(focused(&harness, "Low down"));
    harness.run_steps(40);
    let low = harness.get_by_role_and_label(egui::Role::Link, "Low down").rect();
    assert!(low.height() < 40.0 && low.min.y > 60.0 && low.max.y < 500.0, "{low:?}");
}

/// A long paragraph is laid out in pieces: a link that one ends in is one stop all the same.
#[test]
fn a_link_in_two_pieces_of_a_long_paragraph_is_one_stop() {
    let mut m = web_message(0, "offers@shop.example", "Offer", &[]);
    let words = |n: usize| "word ".repeat(n);
    m.body.html = Some(format!("<p>{}<a href=\"{CLEAN}\">{}</a> end</p>", words(700), words(300)));
    let (app, ids) = app_with(vec![m]);
    let mut harness = window(app, (1280.0, 800.0));
    select(&mut harness, ids[0]);
    assert_eq!(harness.query_all_by_role(egui::Role::Link).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("word"))).count(), 1);
}

/// And it is named as a whole, though the paragraph is cut after its first word.
#[test]
fn a_link_cut_in_two_is_named_as_a_whole() {
    let mut m = web_message(0, "offers@shop.example", "Offer", &[]);
    let before = format!("{}x ", "word ".repeat(799));
    assert_eq!(before.len(), 3_997);
    m.body.html = Some(format!("<p>{before}<a href=\"{CLEAN}\">See the whole offer</a>, {}</p>", "word ".repeat(300)));
    let (app, ids) = app_with(vec![m]);
    let mut harness = window(app, (1280.0, 800.0));
    select(&mut harness, ids[0]);
    assert!(harness.query_by_role_and_label(egui::Role::Link, "See the whole offer").is_some());
}

/// In a message's own window Enter opens the link too.
#[test]
fn enter_opens_a_link_in_a_messages_own_window() {
    let (mut harness, id) = open();
    harness.state_mut().execute("ui.openWindow", json!({"message": id})).unwrap();
    // (Alone: the pane behind shows another.)
    harness.state_mut().session.sel.messages.clear();
    harness.run_steps(6);
    tab_to(&mut harness, "See the whole offer");
    assert_eq!(press(&mut harness, Key::Enter, egui::Modifiers::NONE), [CLEAN]);
}
