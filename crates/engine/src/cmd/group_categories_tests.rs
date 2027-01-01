// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Collapsing the groups of a list arranged by categories (#1999): a message is listed under each
//! of its categories, so a collapsed one hides it there alone, and what is selected, acted on and
//! gone to is the row the owner is on.

use mailcraft_model::{FolderKind, Id, Mailbox, Message};
use serde_json::{Value, json};

use crate::Session;

const NOW: i64 = 1_791_993_600;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// An Inbox arranged by categories, with `mails` (each its categories), the newest first.
fn list(mails: &[&[&str]]) -> (Session, Vec<Id>) {
    let mut s = Session::at(Mailbox::default(), NOW, 0);
    run(&mut s, "account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}}));
    let account = s.mailbox.accounts[0].id;
    let folder = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let ids = mails
        .iter()
        .enumerate()
        .map(|(i, categories)| {
            let date = NOW - 100 * (i as i64 + 1);
            let categories = categories.iter().map(|c| c.to_string()).collect();
            s.mailbox
                .add_message(Message { account, folder, subject: format!("m{i}"), date, received: date, categories, ..Default::default() })
                .unwrap()
        })
        .collect();
    s.mailbox_changed();
    run(&mut s, "folder.select", json!({"id": folder}));
    run(&mut s, "view.sort", json!({"by": "categories"}));
    s.sel.clear_messages();
    (s, ids)
}

/// Each row: its heading, the place of its message in `ids`, and for a collapsed one how many it holds.
fn seen(s: &mut Session, ids: &[Id]) -> Vec<(String, usize, Option<usize>)> {
    let place = |id: Id| ids.iter().position(|x| *x == id).unwrap();
    s.rows().iter().map(|r| (r.group.clone().unwrap_or_default(), place(r.id), r.folded.map(|_| r.members.len()))).collect()
}

fn row(group: &str, message: usize, folded: Option<usize>) -> (String, usize, Option<usize>) {
    (group.into(), message, folded)
}

/// The mail most tests use: under Alpha 0 and 1, under Beta 0 and 2, under Gamma 1 and 2.
const MAILS: [&[&str]; 3] = [&["Alpha", "Beta"], &["Alpha", "Gamma"], &["Beta", "Gamma"]];

#[test]
fn a_collapsed_category_hides_its_messages_there_alone() {
    let (mut s, ids) = list(&MAILS);
    let count = crate::list::listed(&s.rows());
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    let expected = [row("Alpha", 0, None), row("", 1, None), row("Beta", 0, Some(2)), row("Gamma", 1, None), row("", 2, None)];
    assert_eq!(seen(&mut s, &ids), expected);
    assert_eq!(crate::list::listed(&s.rows()), count, "the count doesn't change");
    run(&mut s, "view.collapseAllGroups", json!({}));
    assert_eq!(seen(&mut s, &ids), [row("Alpha", 0, Some(2)), row("Beta", 0, Some(2)), row("Gamma", 1, Some(2))]);
    assert_eq!(crate::list::listed(&s.rows()), count);
    // Its headings stay with Show in Groups off, and so do the switches.
    run(&mut s, "view.groups", json!({"value": false}));
    run(&mut s, "view.expandGroup", json!({"group": "Alpha"}));
    assert_eq!(seen(&mut s, &ids).len(), 4);
    // Kept apart from the other arrangements, and whole in a search.
    run(&mut s, "view.search", json!({"query": "m"}));
    assert_eq!(seen(&mut s, &ids).len(), 6);
}

#[test]
fn a_message_selected_under_another_category_stays_selected_and_is_acted_on() {
    let (mut s, ids) = list(&MAILS);
    // (Message 0 is on top of Beta too: that heading isn't what is selected.)
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    assert_eq!((s.reading(), s.acting_on(), s.selected_alone()), (Some(ids[0]), vec![ids[0]], vec![ids[0]]));
    let rows = s.rows();
    let drawn = s.drawn(&rows);
    assert_eq!(rows.iter().map(|r| drawn.shows(r)).collect::<Vec<_>>(), [true, false, false, false, false]);
    // Also one named without its row, whose first is in the collapsed category.
    run(&mut s, "mail.select", json!({"id": ids[2]}));
    assert_eq!((s.reading(), s.sel.focus_copy()), (Some(ids[2]), 1));
    assert_eq!(seen(&mut s, &ids)[2], row("Beta", 0, Some(2)), "and nothing expands for it");
}

#[test]
fn nothing_acts_on_a_collapsed_category_whose_message_is_shown_under_another() {
    let (mut s, ids) = list(&MAILS);
    run(&mut s, "mail.select", json!({"id": ids[2], "copy": 0}));
    // Left, on Beta's second row: the heading has the focus, though both its messages are shown elsewhere.
    run(&mut s, "view.collapseGroup", json!({}));
    assert_eq!((s.sel.messages.clone(), s.sel.focus_copy()), (vec![ids[0]], 1));
    assert_eq!((s.reading(), s.acting_on(), s.selected_alone()), (None, vec![], vec![]));
    let rows = s.rows();
    let drawn = s.drawn(&rows);
    assert_eq!(rows.iter().map(|r| drawn.shows(r)).collect::<Vec<_>>(), [false, false, true, false, false]);
    let _ = s.run("mail.delete", &json!({}));
    assert_eq!(seen(&mut s, &ids).len(), 5);
    // The arrows go on from there, and Right expands it.
    run(&mut s, "mail.next", json!({}));
    assert_eq!((s.reading(), s.sel.focus_copy()), (Some(ids[1]), 1));
    run(&mut s, "mail.previous", json!({}));
    assert_eq!(s.reading(), None);
    run(&mut s, "view.expandGroup", json!({}));
    assert_eq!((seen(&mut s, &ids).len(), s.reading()), (6, Some(ids[0])));
}

#[test]
fn a_range_and_select_all_take_what_is_shown() {
    let (mut s, ids) = list(&[&["Alpha"], &["Beta", "Gamma"], &["Beta"], &["Delta"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    // From Alpha over the collapsed Beta to message 3 before Gamma's: Beta's message isn't taken.
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "mail.next", json!({"extend": true}));
    run(&mut s, "mail.next", json!({"extend": true}));
    assert_eq!(s.acting_on(), [ids[0], ids[3]]);
    // One started on the heading leaves it out.
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0}));
    assert_eq!(s.reading(), None);
    run(&mut s, "mail.next", json!({"extend": true}));
    assert_eq!(s.acting_on(), [ids[3]]);
    // Ctrl+click on the heading adds nothing.
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0, "extend": true}));
    assert_eq!(s.acting_on(), [ids[0]]);
    // Select All takes a message by the row it is shown in; message 2 is hidden.
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0}));
    run(&mut s, "mail.selectAll", json!({}));
    let mut all = s.acting_on();
    all.sort_unstable();
    assert_eq!(all, [ids[0], ids[1], ids[3]]);
}

#[test]
fn a_message_asked_for_from_elsewhere_expands_only_what_hides_it() {
    let (mut s, ids) = list(&[&["Alpha", "Beta"], &["Alpha"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Alpha"}));
    run(&mut s, "mail.select", json!({"id": ids[0], "elsewhere": true}));
    assert_eq!((s.reading(), seen(&mut s, &ids).len()), (Some(ids[0]), 2));
    run(&mut s, "mail.select", json!({"id": ids[1], "elsewhere": true}));
    assert_eq!((s.reading(), seen(&mut s, &ids).len()), (Some(ids[1]), 3));
    // Also one that isn't the first of the collapsed category.
    let (mut s, ids) = list(&[&["Alpha"], &["Alpha", "Beta"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Alpha"}));
    run(&mut s, "mail.select", json!({"id": ids[1], "elsewhere": true}));
    assert_eq!((s.reading(), seen(&mut s, &ids).len()), (Some(ids[1]), 2));
}

#[test]
fn a_removal_goes_on_from_the_row_the_owner_was_on() {
    let (mut s, ids) = list(&[&["Alpha", "Gamma"], &["Alpha", "Beta"], &["Beta"], &["Gamma"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Alpha"}));
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    // Message 0, deleted under Gamma: the next one there, not what is at the top.
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.reading(), Some(ids[3]));
    // The last of Gamma: up to Beta's heading, which acts on nothing.
    run(&mut s, "mail.delete", json!({}));
    assert_eq!((s.reading(), s.sel.messages.clone()), (None, vec![ids[1]]));
    let rows = s.rows();
    let at = s.sel.focus_in(&rows).unwrap();
    assert_eq!(rows[at].group.as_deref(), Some("Beta"));
}

#[test]
fn an_owners_category_called_no_category_folds_apart() {
    let (mut s, ids) = list(&[&["No category"], &[]]);
    run(&mut s, "view.collapseGroup", json!({"id": ids[0]}));
    assert_eq!(seen(&mut s, &ids), [row("No category", 1, None), row("No category", 0, Some(1))]);
    assert!(s.run("view.collapseGroup", &json!({"id": ids[0], "copy": 3})).is_err());
    assert!(s.run("view.collapseGroup", &json!({"id": ids[0], "copy": "x"})).is_err());
}

/// Going from a heading to a Ctrl+click leaves the heading's message behind, wherever it is shown.
#[test]
fn a_ctrl_click_after_a_heading_adds_no_message_of_it() {
    let (mut s, ids) = list(&[&["Alpha"], &["Beta", "Gamma"]]);
    let on_beta = |s: &mut Session| {
        run(s, "mail.select", json!({"id": ids[1], "copy": 0}));
        assert_eq!(s.reading(), None);
    };
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    on_beta(&mut s);
    run(&mut s, "mail.select", json!({"id": ids[0], "extend": true}));
    assert_eq!((s.sel.messages.clone(), s.acting_on()), (vec![ids[0]], vec![ids[0]]));
    // On the row it is shown in, it is selected, not let go of.
    on_beta(&mut s);
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 1, "extend": true}));
    assert_eq!(s.acting_on(), [ids[1]]);
    // On the heading again: nothing is selected.
    on_beta(&mut s);
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0, "extend": true}));
    assert_eq!(s.acting_on(), Vec::<Id>::new());
}

/// The rows of a message are numbered down the list, so a category more, another order or the one
/// clicked before gives the row it is selected in another number. It stays the one selected.
#[test]
fn a_message_stays_selected_when_its_rows_are_numbered_anew() {
    let reads = |s: &mut Session, id: Id, group: &str| {
        assert_eq!((s.reading(), s.acting_on()), (Some(id), vec![id]), "{group}");
        let rows = s.rows();
        let at = s.sel.focus_in(&rows).unwrap();
        assert_eq!(rows[..=at].iter().rev().find_map(|r| r.group.as_deref()), Some(group));
        assert_eq!(s.sel.focus_copy(), rows[at].copy);
    };
    let (mut s, ids) = list(&[&["Beta"], &["Gamma"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    run(&mut s, "mail.select", json!({"id": ids[1]}));
    run(&mut s, "mail.categorize", json!({"category": "Beta", "value": true}));
    reads(&mut s, ids[1], "Gamma");
    run(&mut s, "view.sort", json!({"by": "date"}));
    run(&mut s, "mail.select", json!({"id": ids[1]}));
    run(&mut s, "view.sort", json!({"by": "categories"}));
    reads(&mut s, ids[1], "Gamma");

    // The focus falls back to a message whose first row is in the collapsed category.
    let (mut s, ids) = list(&[&["Alpha"], &["Beta", "Gamma"], &["Gamma"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 1, "extend": true}));
    run(&mut s, "mail.select", json!({"id": ids[2], "extend": true}));
    run(&mut s, "mail.select", json!({"id": ids[2], "extend": true}));
    assert_eq!((s.reading(), s.acting_on()), (Some(ids[1]), vec![ids[0], ids[1]]));
}

/// A heading stays what is selected while its message's rows are numbered anew, and when the
/// category empties, its message isn't selected in its place.
#[test]
fn a_heading_never_turns_into_its_message() {
    let (mut s, ids) = list(&[&["Beta", "Gamma"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    run(&mut s, "mail.select", json!({"id": ids[0], "copy": 0}));
    run(&mut s, "mail.categorize", json!({"ids": [ids[0]], "category": "Alpha", "value": true}));
    assert_eq!((s.sel.messages.clone(), s.acting_on(), s.sel.focus_copy()), (vec![ids[0]], vec![], 1));
    run(&mut s, "mail.categorize", json!({"ids": [ids[0]], "category": "Beta", "value": false}));
    assert_eq!((s.reading(), s.acting_on()), (None, vec![]));
}

/// Nor when its message alone leaves the category and others stay in it.
#[test]
fn a_heading_whose_message_left_the_category_selects_nothing() {
    let (mut s, ids) = list(&MAILS);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    run(&mut s, "mail.select", json!({"id": ids[0], "copy": 1}));
    assert!(s.focus_on_collapsed_group());
    run(&mut s, "mail.categorize", json!({"ids": [ids[0]], "category": "Beta", "value": false}));
    assert_eq!((s.sel.messages.clone(), s.focus_on_collapsed_group(), s.acting_on()), (vec![], false, vec![]));
}

/// A range goes on from the heading it was started on, also back over it.
#[test]
fn a_range_from_a_heading_turns_round_at_the_heading() {
    let (mut s, ids) = list(&[&["Alpha"], &["Beta", "Gamma"], &["Delta"]]);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    let on_beta = |s: &mut Session| run(s, "mail.select", json!({"id": ids[1], "copy": 0}));
    // Down to Delta, and back up to Alpha: Delta isn't in it any more.
    on_beta(&mut s);
    run(&mut s, "mail.next", json!({"extend": true}));
    assert_eq!(s.acting_on(), [ids[2]]);
    run(&mut s, "mail.previous", json!({"extend": true}));
    run(&mut s, "mail.previous", json!({"extend": true}));
    assert_eq!(s.acting_on(), [ids[0]]);
    // The same with Shift+click.
    on_beta(&mut s);
    run(&mut s, "mail.select", json!({"id": ids[2], "range": true}));
    assert_eq!(s.acting_on(), [ids[2]]);
    run(&mut s, "mail.select", json!({"id": ids[0], "range": true}));
    assert_eq!(s.acting_on(), [ids[0]]);
}

/// Once its group is expanded, the focus is on a message, which stays selected when it leaves the
/// category.
#[test]
fn a_heading_expanded_is_forgotten() {
    for all in [true, false] {
        for id in ["view.expandGroup", "view.expandAllGroups"] {
            let (mut s, ids) = list(&[&["Alpha", "Beta"], &["Gamma"]]);
            if all {
                run(&mut s, "view.collapseGroup", json!({"group": "Gamma"}));
            }
            run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
            run(&mut s, "mail.select", json!({"id": ids[0], "copy": 1}));
            assert_eq!(s.reading(), None);
            run(&mut s, id, json!({}));
            assert_eq!((s.reading(), s.sel.on_group.clone()), (Some(ids[0]), None), "{id}");
            run(&mut s, "mail.categorize", json!({"ids": [ids[0]], "category": "Beta", "value": false}));
            assert_eq!(s.acting_on(), [ids[0]], "{id}");
        }
    }
}

/// Collapsing a category round the focus leaves a message selected under another one alone, also
/// when it is the one the heading says.
#[test]
fn a_message_picked_elsewhere_outlives_the_focus_in_a_collapsed_group() {
    let (mut s, ids) = list(&[&["Alpha", "Beta"], &["Beta", "Gamma"]]);
    run(&mut s, "mail.select", json!({"id": ids[0]}));
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0, "extend": true}));
    assert_eq!(s.sel.messages, ids);
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    assert_eq!(seen(&mut s, &ids), [row("Alpha", 0, None), row("Beta", 0, Some(2)), row("Gamma", 1, None)]);
    assert_eq!(s.sel.messages, [ids[0]]);
    let rows = s.rows();
    assert_eq!(s.sel.focus_in(&rows), Some(0), "on its own row, not on the heading");
    let trash = |s: &Session| s.mailbox.message(ids[0]).and_then(|m| s.mailbox.folder(m.folder)).map(|f| f.kind) == Some(FolderKind::Deleted);
    run(&mut s, "mail.delete", json!({}));
    assert!(trash(&s), "Delete acts on it");
}

/// The focus such a collapse leaves is on the row the message is seen on: Delete goes on from there,
/// not from the heading.
#[test]
fn after_a_collapse_round_the_focus_delete_goes_on_below_the_message() {
    let (mut s, ids) = list(&[&["Beta", "Gamma"], &["Beta", "Delta"], &["Gamma"]]);
    run(&mut s, "mail.select", json!({"id": ids[0], "copy": 1}));
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0, "extend": true}));
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    assert_eq!((s.sel.messages.clone(), s.sel.focus_copy()), (vec![ids[0]], 1));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [ids[2]]);
}

/// A message picked under one category stays the focus there when the group of another is collapsed.
#[test]
fn after_a_collapse_the_focus_is_on_the_row_that_was_picked() {
    let (mut s, ids) = list(&[&["Beta", "Delta", "Gamma"], &["Beta"], &["Delta"], &["Gamma"]]);
    run(&mut s, "mail.select", json!({"id": ids[0], "copy": 2}));
    run(&mut s, "mail.select", json!({"id": ids[1], "copy": 0, "extend": true}));
    run(&mut s, "view.collapseGroup", json!({"group": "Beta"}));
    assert_eq!((s.sel.messages.clone(), s.sel.focus_copy()), (vec![ids[0]], 2));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.sel.messages, [ids[3]]);
}
