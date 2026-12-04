// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folder tree Move Items and Copy Items choose a folder from (#566): it opens all open or
//! down to the folder chosen, a folder's subfolders are opened and closed, a search narrows it and
//! keeps the folders above each match, a folder that can't be chosen is shown and never marked,
//! and a mailbox of thousands of folders is looked through a few thousand a frame. Every name is
//! invented.

use mailcraft_model::{Id, Mailbox};

use crate::folder_tree::{FolderTree, Opened};

/// The folders added under the local account: Clients, with Ågård Bygg (with Invoices 2026 in
/// it) and Other; and Projects, with Harbour in it.
struct Tree {
    mb: Mailbox,
    clients: Id,
    agard: Id,
    invoices: Id,
    other: Id,
    projects: Id,
    harbour: Id,
}

fn tree() -> Tree {
    let mut mb = Mailbox::with_local_account("", "");
    let account = mb.accounts[0].id;
    let clients = mb.add_folder(account, None, "Clients").unwrap();
    let agard = mb.add_folder(account, Some(clients), "Ågård Bygg").unwrap();
    let invoices = mb.add_folder(account, Some(agard), "Invoices 2026").unwrap();
    let other = mb.add_folder(account, Some(clients), "Other").unwrap();
    let projects = mb.add_folder(account, None, "Projects").unwrap();
    let harbour = mb.add_folder(account, Some(projects), "Harbour").unwrap();
    Tree { mb, clients, agard, invoices, other, projects, harbour }
}

fn folder_tree(t: &Tree, opened: Opened, marked: Option<Id>, fixed: &[Id]) -> FolderTree {
    let (rows, _) = crate::ribbon::account_folder_rows(&t.mb, t.mb.accounts.iter().collect());
    FolderTree::new(rows, opened, marked, fixed.iter().copied().collect())
}

/// Searches for `text` and looks through every folder, as the frames that follow typing do.
fn search(tree: &mut FolderTree, text: &str) {
    tree.search(text);
    while tree.scan() {}
}

#[test]
fn it_opens_every_folder_or_only_the_way_to_the_one_chosen() {
    let t = tree();
    let mut all = folder_tree(&t, Opened::All, None, &[]);
    let seen = all.shown_folders();
    for id in [t.clients, t.agard, t.invoices, t.other, t.projects, t.harbour] {
        assert!(seen.contains(&id), "{id} is shown when every folder is open");
    }
    let mut down = folder_tree(&t, Opened::Down(Some(t.invoices)), Some(t.invoices), &[]);
    let seen = down.shown_folders();
    for id in [t.clients, t.agard, t.invoices, t.other, t.projects] {
        assert!(seen.contains(&id), "{id} is shown: on the way to the folder chosen, or at the top");
    }
    assert!(!seen.contains(&t.harbour), "a folder not on the way to the one chosen stays closed");
    assert_eq!(down.marked(), Some(t.invoices));
}

#[test]
fn closing_a_folder_hides_its_subfolders_and_opening_shows_them() {
    let t = tree();
    let mut tree = folder_tree(&t, Opened::All, Some(t.invoices), &[]);
    tree.set_open(t.clients, false);
    let seen = tree.shown_folders();
    assert!(seen.contains(&t.clients) && seen.contains(&t.projects));
    for id in [t.agard, t.invoices, t.other] {
        assert!(!seen.contains(&id), "{id} is under a closed folder");
    }
    assert_eq!(tree.marked(), None, "a folder no longer shown isn't marked");
    tree.set_open(t.clients, true);
    assert!(tree.shown_folders().contains(&t.invoices), "opened again: shown again");
}

#[test]
fn a_search_narrows_the_tree_and_keeps_the_folders_above_each_match() {
    let t = tree();
    let mut tree = folder_tree(&t, Opened::All, None, &[]);
    // Case and accents aside.
    search(&mut tree, "AGARD");
    let seen = tree.shown_folders();
    assert_eq!(seen, vec![t.clients, t.agard, t.invoices], "the matches and the folder above them, in order");
    assert_eq!(tree.marked(), Some(t.agard), "the first match is marked");
    search(&mut tree, "invoices 2026");
    assert_eq!(tree.shown_folders(), vec![t.clients, t.agard, t.invoices]);
    assert_eq!(tree.marked(), Some(t.invoices));
    search(&mut tree, "no such folder");
    assert!(tree.shown_folders().is_empty());
    assert_eq!(tree.marked(), None);
    // Cleared: the whole tree again.
    search(&mut tree, "harbour");
    search(&mut tree, "");
    assert!(tree.shown_folders().contains(&t.other));
    assert_eq!(tree.marked(), Some(t.harbour), "the folder marked stays marked");
}

#[test]
fn a_search_never_marks_a_folder_that_can_t_be_chosen() {
    let t = tree();
    let mut tree = folder_tree(&t, Opened::All, Some(t.agard), &[t.agard]);
    assert_eq!(tree.marked(), None, "a folder that can't be chosen isn't marked when the tree opens");
    assert!(!tree.offers(t.agard) && tree.offers(t.invoices) && !tree.offers(987_654));
    search(&mut tree, "agard");
    assert!(tree.shown_folders().contains(&t.agard), "shown, for the folders under it");
    assert_eq!(tree.marked(), Some(t.invoices), "the first match that can be chosen is marked");
    assert!(!tree.mark(t.agard), "nor can it be marked by a click");
}

#[test]
fn a_search_is_capped_and_without_control_characters() {
    let t = tree();
    let mut tree = folder_tree(&t, Opened::All, None, &[]);
    search(&mut tree, &format!("{}\u{0}\n", "x".repeat(10_000)));
    assert!(tree.query().chars().count() <= 120);
    assert!(!tree.query().chars().any(char::is_control));
    assert!(tree.shown_folders().is_empty());
}

/// A mailbox of ten thousand folders: a search looks through at most a few thousand a frame,
/// and the tree opens with only the folders on the way to the one chosen open.
#[test]
fn thousands_of_folders_are_searched_a_few_thousand_a_frame() {
    let mut mb = Mailbox::with_local_account("", "");
    let account = mb.accounts[0].id;
    let mut last = 0;
    let mut first_parent = 0;
    for p in 0..100 {
        let parent = mb.add_folder(account, None, &format!("Year {p:03}")).unwrap();
        if p == 0 {
            first_parent = parent;
        }
        for i in 0..100 {
            last = mb.add_folder(account, Some(parent), &format!("Case{p:03}x{i:03}")).unwrap();
        }
    }
    let accounts = mb.accounts.iter().collect();
    let (rows, _) = crate::ribbon::account_folder_rows(&mb, accounts);
    assert!(rows.len() > 10_000);
    let mut tree = FolderTree::new(rows, Opened::Down(Some(last)), Some(last), Default::default());
    let seen = tree.shown_folders();
    assert!(seen.contains(&last) && seen.contains(&first_parent));
    assert!(seen.len() < 300, "only the way to the folder chosen is open: {}", seen.len());
    tree.search("CASE099X099");
    let mut frames = 0;
    while tree.scan() {
        frames += 1;
        assert!(frames < 10, "the search ends");
    }
    // (Over ten thousand folders, a frame's share at a time: three frames, the last one ending it.)
    assert!(frames >= 2, "{frames}");
    assert_eq!(tree.marked(), Some(last));
    assert_eq!(tree.shown_folders().len(), 2, "the match and the folder above it");
}
