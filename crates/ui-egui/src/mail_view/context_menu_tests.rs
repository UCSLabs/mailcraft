// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's menu of a message (a right click on its row), as the design has it: the quick
//! actions in a row at its top, the categories under Categorize with a heading, Messages from
//! Sender under Find Related and More Actions, Forward as Attachment under More Actions, the times
//! under Snooze; each item runs what the other themes' runs, and each has a name. The other themes
//! keep their own menu.

use egui::PointerButton;
use egui::accesskit::Role;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use mailcraft_model::Id;
use serde_json::json;

use crate::people_view::testing::{self, Window};

const MOCKUPS: &str = "Homepage mockups, round three";

/// The window in `theme`, the reminders out of the way.
fn window(theme: &str) -> Window {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
    w.run_steps(3);
    w
}

fn mockups(w: &Window) -> Id {
    w.state().session.mailbox.messages.values().find(|m| m.subject == MOCKUPS).map(|m| m.id).unwrap()
}

/// A right click on the row of `id`.
fn right_click(w: &mut Window, id: Id) {
    let pos = w.state().hit.rect("message", id).unwrap_or_else(|| panic!("no row for {id}")).center();
    testing::click(w, pos, PointerButton::Secondary, 1);
    w.run_steps(3);
}

/// The buttons named `label` exactly (a menu item's name may end with its key: `starts`).
fn buttons<'h>(w: &'h Window, label: &'h str) -> Vec<egui_kittest::Node<'h>> {
    w.query_all(By::new().role(Role::Button).label_contains(label))
        .filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(label)))
        .collect()
}

/// The one button whose name starts with `label`.
fn button<'h>(w: &'h Window, label: &'h str) -> egui_kittest::Node<'h> {
    let mut found = buttons(w, label);
    assert_eq!(found.len(), 1, "one {label}: {:?}", found.iter().map(|n| n.accesskit_node().label()).collect::<Vec<_>>());
    found.remove(0)
}

/// Opens the submenu `label` of the menu (a submenu opens under the pointer).
fn open(w: &mut Window, label: &str) {
    button(w, label).hover();
    w.run_steps(8);
}

const QUICK: [&str; 5] = ["Reply", "Reply All", "Forward", "Archive", "Delete"];

/// The quick actions: side by side, the first thing in the menu, over Mark as Unread.
#[test]
fn the_quick_actions_are_a_row_at_its_top() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    let unread = button(&w, "Mark as Unread").rect();
    // The ribbon and the reading pane have buttons of these names too: the menu's are just over
    // its first row.
    let quick: Vec<egui::Rect> = QUICK
        .iter()
        .map(|label| {
            let near = w
                .query_all(By::new().role(Role::Button).label(label))
                .map(|n| n.rect())
                .filter(|r| r.bottom() <= unread.top() && unread.top() - r.bottom() < 30.0 && r.left() >= unread.left() - 10.0)
                .collect::<Vec<_>>();
            assert_eq!(near.len(), 1, "{label} among the quick actions");
            near[0]
        })
        .collect();
    for pair in quick.windows(2) {
        assert!((pair[0].top() - pair[1].top()).abs() < 0.5 && pair[0].right() <= pair[1].left() + 0.5, "side by side: {quick:?}");
    }
    assert!(quick[4].right() <= unread.right() + 0.5 && quick[0].left() >= unread.left() - 0.5, "as wide as the menu: {quick:?} {unread:?}");
}

/// A quick action runs its command on the message clicked, and the menu shuts.
#[test]
fn a_quick_action_runs_its_command() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    let unread = button(&w, "Mark as Unread").rect();
    let reply_all = w
        .query_all(By::new().role(Role::Button).label("Reply All"))
        .find(|n| n.rect().bottom() <= unread.top() && unread.top() - n.rect().bottom() < 30.0)
        .map(|n| n.rect().center())
        .unwrap();
    testing::click(&mut w, reply_all, PointerButton::Primary, 1);
    w.run_steps(4);
    let compose = w.state().session.compose.as_ref().expect("Reply All writes a message");
    assert_eq!(compose.source, Some(id));
    assert!(compose.subject.starts_with("RE: "), "{}", compose.subject);
    assert!(buttons(&w, "Mark as Unread").is_empty(), "the menu shut");
}

/// Forward as Attachment is under More Actions, and forwards the message as an attachment.
#[test]
fn forward_as_attachment_is_under_more_actions() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    assert!(buttons(&w, "Forward as Attachment").is_empty(), "not at the top level");
    open(&mut w, "More Actions");
    for label in ["Open in a Window", "Reply and Delete", "Messages from Sender", "Save Message As…", "View Source", "Details"] {
        assert_eq!(buttons(&w, label).len(), 1, "{label} under More Actions");
    }
    button(&w, "Forward as Attachment").click();
    w.run_steps(4);
    let compose = w.state().session.compose.as_ref().expect("a message being written");
    assert_eq!(compose.source, Some(id));
    assert!(compose.attachments.iter().any(|a| a.mime == "message/rfc822"), "{:?}", compose.attachments.iter().map(|a| &a.name).collect::<Vec<_>>());
}

/// Find Related has Find Related Messages and Messages from Sender: the latter looks for the
/// sender of the message clicked.
#[test]
fn messages_from_sender_is_under_find_related() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    open(&mut w, "Find Related");
    assert_eq!(buttons(&w, "Find Related Messages").len(), 1);
    button(&w, "Messages from Sender").click();
    w.run_steps(3);
    let sender = w.state().session.mailbox.message(id).map(|m| m.from.email.trim().to_string()).unwrap();
    assert_eq!(w.state().session.view.search, format!("from:{}", mailcraft_model::search::keyword_value(&sender)));
}

/// Categorize has its heading, the categories, Clear All Categories and All Categories…; a click
/// on one gives it to the message.
#[test]
fn categorize_has_a_heading_and_the_categories() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    open(&mut w, "Categorize");
    assert!(w.query_by_label("Categories").is_some(), "the heading");
    assert_eq!(buttons(&w, "Clear All Categories").len(), 1);
    assert_eq!(buttons(&w, "All Categories…").len(), 1);
    let has = |w: &Window, name: &str| w.state().session.mailbox.message(id).is_some_and(|m| m.has_category(name));
    let name = ["Green category", "Orange category", "Purple category"].into_iter().find(|n| !has(&w, n)).unwrap();
    button(&w, name).click();
    w.run_steps(3);
    assert!(has(&w, name), "{name} given");
}

/// Every item of the menu and of its submenus has a name, for a screen reader.
#[test]
fn every_item_has_a_name() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    let before = w.unnamed_widgets();
    let added = |w: &Window| w.unnamed_widgets().into_iter().filter(|x| !before.contains(x)).collect::<Vec<_>>();
    right_click(&mut w, id);
    assert_eq!(added(&w), Vec::<String>::new(), "the menu");
    for sub in ["Follow Up", "Categorize", "Junk", "Find Related", "More Actions"] {
        open(&mut w, sub);
        assert_eq!(added(&w), Vec::<String>::new(), "{sub}");
    }
}

/// In Modern Dark too it is the card look's menu.
#[test]
fn the_dark_theme_has_it_too() {
    let mut w = window("modernDark");
    let id = mockups(&w);
    right_click(&mut w, id);
    assert_eq!(buttons(&w, "More Actions").len(), 1);
}

/// The other themes keep their menu: Open in a Window and Forward as Attachment at its top level,
/// no quick actions, no More Actions.
#[test]
fn the_classic_look_keeps_its_menu() {
    let mut w = window("classicLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    for label in ["Open in a Window", "Forward as Attachment", "Messages from Sender", "View Source"] {
        assert_eq!(buttons(&w, label).len(), 1, "{label}");
    }
    assert!(
        buttons(&w, "More Actions").is_empty()
            && buttons(&w, "Find Related").iter().all(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Find Related Messages")))
    );
}

/// Snooze is a submenu with the times of Home › Snooze, and a snoozed message has Return Now.
#[test]
fn a_message_is_snoozed_and_returned_from_the_menu() {
    let mut w = window("modernLight");
    let id = mockups(&w);
    right_click(&mut w, id);
    assert!(buttons(&w, "Return Now").is_empty(), "nothing waits");
    open(&mut w, "Snooze");
    button(&w, "Tomorrow").click();
    w.run_steps(4);
    let waits = |w: &Window| w.state().session.mailbox.message(id).and_then(|m| m.snooze).is_some_and(|z| z.waiting());
    assert!(waits(&w));
    let mb = &w.state().session.mailbox;
    let folder = mb.snoozed_folder(mb.message(id).unwrap().account).unwrap();
    w.state_mut().run("folder.select", json!({"id": folder})).unwrap();
    w.run_steps(3);
    right_click(&mut w, id);
    button(&w, "Return Now").click();
    w.run_steps(4);
    assert!(!waits(&w));
}
