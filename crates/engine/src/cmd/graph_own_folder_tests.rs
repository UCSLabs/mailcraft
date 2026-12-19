// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A folder the server keeps although no well-known name tells it apart (RSS Feeds, #1069): when
//! the server refuses to move or delete it as one of its own, it is put back where the server has
//! it, the owner is told, and it is never offered for renaming, moving or deleting again. A folder
//! of the owner's still goes. The servers' answers are written out by hand, as `mailcraft-net`
//! gives them.

use serde_json::json;

use mailcraft_model::sync::FolderChangeDone;

use super::*;

const ACCOUNT_EMAIL: &str = "owner@example.org";

fn folder(id: &str, name: &str, kind: FolderKind, well_known: bool) -> GraphFolder {
    GraphFolder { id: id.into(), name: name.into(), kind, well_known, ..Default::default() }
}

/// The special folders, RSS Feeds (which no well-known name marks) and Projects (the owner's).
fn server() -> Vec<GraphFolder> {
    vec![
        folder("in", "Inbox", FolderKind::Inbox, true),
        folder("dr", "Drafts", FolderKind::Drafts, true),
        folder("se", "Sent Items", FolderKind::Sent, true),
        folder("de", "Deleted Items", FolderKind::Deleted, true),
        folder("ju", "Junk Email", FolderKind::Junk, true),
        folder("rs", "RSS Feeds", FolderKind::Custom, false),
        folder("pr", "Projects", FolderKind::Custom, false),
    ]
}

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": ACCOUNT_EMAIL, "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    take(&mut s, account, Vec::new());
    (s, account)
}

/// A run that answered `changes` and listed the server's folders as they are.
fn take(s: &mut Session, account: Id, changes: Vec<FolderChangeDone>) -> Value {
    let listing = FolderListing { folders: server(), complete: true };
    let result = GraphMailResult { account, email: ACCOUNT_EMAIL.into(), changes, listing: Some(listing), ..Default::default() };
    apply_graph_mail(s, result).unwrap()
}

fn own() -> ChangeOutcome {
    ChangeOutcome::OwnFolder { why: "the server keeps this folder and doesn't let it be moved or deleted".into() }
}

#[test]
fn a_folder_the_server_wont_let_go_of_is_put_back_said_and_never_offered_again() {
    let (mut s, account) = session();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.view.folder = rss;
    // Not known as the server's yet: it can be deleted here, into Deleted Items.
    assert!(s.enabled("folder.delete"));
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    assert_eq!(s.mailbox.folder(rss).unwrap().parent, s.mailbox.folder_of_kind(account, FolderKind::Deleted));
    let changes = graph_mail_request(&s, account).unwrap().changes;
    assert!(matches!(changes.as_slice(), [FolderChange::Move { id, .. }] if id == "rs"), "{changes:?}");

    // The server says it is one of its own.
    let refused = changes.into_iter().map(|change| FolderChangeDone { change, outcome: own() }).collect();
    let answer = take(&mut s, account, refused);
    let errors = answer["errors"].to_string();
    assert!(errors.contains("RSS Feeds") && errors.contains("server keeps this folder"), "{errors}");
    let f = s.mailbox.folder(rss).unwrap();
    assert_eq!((f.parent, f.name.as_str(), f.server_owned()), (None, "RSS Feeds", true));
    // Nothing more goes up for it, and it can't be renamed, moved or deleted again.
    assert_eq!(folder_changes(&s.mailbox, account, 10), (vec![], 0));
    s.view.folder = rss;
    for id in ["folder.rename", "folder.move", "folder.delete"] {
        assert!(!s.enabled(id), "{id}");
    }
    let said = s.run("folder.delete", &json!({"id": rss})).unwrap_err().to_string();
    assert!(said.contains("server keeps this folder"), "{said}");
    assert!(s.run("folder.rename", &json!({"id": rss, "name": "Feeds"})).is_err());
    assert_eq!(s.mailbox.folder(rss).map(|f| (f.name.as_str(), f.parent)), Some(("RSS Feeds", None)));
    // The mark outlasts the next listing, which doesn't say it.
    take(&mut s, account, Vec::new());
    assert!(s.mailbox.folder(rss).unwrap().server_owned());
}

#[test]
fn a_folder_numbered_on_its_way_into_deleted_items_gets_its_name_back() {
    let (mut s, account) = session();
    // A folder of the same name is in Deleted Items already: the one deleted is numbered there.
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    s.mailbox.add_folder(account, Some(deleted), "RSS Feeds").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    assert_eq!(s.mailbox.folder(rss).unwrap().name, "RSS Feeds (2)");
    let move_only: Vec<FolderChangeDone> = graph_mail_request(&s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Move { id, .. } | FolderChange::Rename { id, .. } if id == "rs"))
        .map(|change| FolderChangeDone { change, outcome: own() })
        .collect();
    take(&mut s, account, move_only);
    let f = s.mailbox.folder(rss).unwrap();
    assert_eq!((f.parent, f.name.as_str()), (None, "RSS Feeds"));
}

#[test]
fn a_deletion_for_good_the_server_refuses_as_its_own_brings_it_back_marked() {
    let (mut s, account) = session();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    // Already in Deleted Items here (an earlier version left it there): deleted for good.
    s.mailbox.folder_mut(rss).unwrap().parent = Some(deleted);
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    assert!(s.mailbox.folder_by_server(account, "rs").is_none());
    let changes: Vec<FolderChangeDone> = graph_mail_request(&s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Delete { id, .. } if id == "rs"))
        .map(|change| FolderChangeDone { change, outcome: own() })
        .collect();
    assert_eq!(changes.len(), 1);
    let answer = take(&mut s, account, changes);
    assert!(answer["errors"].to_string().contains("Couldn't delete a folder"), "{answer}");
    // The server still has it where it was: back here, marked, and nothing waits to go.
    let back = s.mailbox.folder_by_server(account, "rs").unwrap();
    let f = s.mailbox.folder(back).unwrap();
    assert_eq!((f.parent, f.server_owned()), (None, true));
    assert!(s.mailbox.queued.is_empty());
    assert_eq!(folder_changes(&s.mailbox, account, 10), (vec![], 0));
}

#[test]
fn a_folder_of_the_owners_still_goes_and_an_ordinary_refusal_marks_nothing() {
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    s.view.folder = projects;
    assert!(s.enabled("folder.delete"));
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    let changes = graph_mail_request(&s, account).unwrap().changes;
    // The server says no for another reason (a 400): put back, and still the owner's.
    let refused = changes
        .into_iter()
        .map(|change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "the server says the change isn't one it can make".into() } })
        .collect();
    take(&mut s, account, refused);
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.server_owned()), (None, false));
    s.view.folder = projects;
    assert!(s.enabled("folder.delete"));
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    assert_eq!(s.mailbox.folder(projects).unwrap().parent, s.mailbox.folder_of_kind(account, FolderKind::Deleted));
}

#[test]
fn a_bare_403_puts_the_folder_back_by_its_name_says_so_and_marks_nothing() {
    // A 403 without the server's code for its own folders may pass (a policy changed, a token
    // short of a scope): the folder goes back where the server has it, its name too, the owner
    // is told, nothing is sent again, and it can be deleted later.
    let (mut s, account) = session();
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    s.mailbox.add_folder(account, Some(deleted), "Projects").unwrap();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    assert_eq!(s.mailbox.folder(projects).unwrap().name, "Projects (2)");
    let refused: Vec<FolderChangeDone> = graph_mail_request(&s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Move { id, .. } | FolderChange::Rename { id, .. } if id == "pr"))
        .map(|change| FolderChangeDone {
            change,
            outcome: ChangeOutcome::Refused { why: "the server says this account may not make that change".into() },
        })
        .collect();
    assert!(!refused.is_empty());
    let answer = take(&mut s, account, refused);
    let errors = answer["errors"].to_string();
    assert!(errors.contains("Couldn't move the folder \\\"Projects\\\"") && errors.contains("may not"), "{errors}");
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.name.as_str(), f.server_owned()), (None, "Projects", false));
    let again = folder_changes(&s.mailbox, account, 10).0;
    assert!(!again.iter().any(|c| matches!(c, FolderChange::Move { id, .. } | FolderChange::Rename { id, .. } if id == "pr")), "{again:?}");
    s.view.folder = projects;
    for id in ["folder.rename", "folder.move", "folder.delete"] {
        assert!(s.enabled(id), "{id}");
    }
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    assert_eq!(s.mailbox.folder(projects).unwrap().parent, Some(deleted));
}

#[test]
fn a_refused_move_puts_the_folder_back_in_its_old_place_too() {
    // #1514: moving clears the folder's place among its siblings; a refusal restores it.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    let place = s.mailbox.folder(projects).unwrap().place;
    assert!(place.is_some());
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    assert_eq!(s.mailbox.folder(projects).unwrap().place, None);
    let refused: Vec<FolderChangeDone> = graph_mail_request(&s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Move { id, .. } if id == "pr"))
        .map(|change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "the server says no".into() } })
        .collect();
    assert!(!refused.is_empty());
    take(&mut s, account, refused);
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place, f.place_before_move), (None, place, None));
    let top: Vec<Id> = s.mailbox.children(account, None).iter().map(|f| f.id).collect();
    assert!(top.iter().position(|i| *i == rss) < top.iter().position(|i| *i == projects));
}

#[test]
fn a_refused_move_puts_the_folder_back_in_its_old_place_after_its_new_siblings_were_reordered() {
    // #1960: the folders of its new parent put in another order while the move waits (which
    // places it there too), the refusal still puts it back in its old place.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    let place = s.mailbox.folder(projects).unwrap().place;
    assert!(place.is_some());
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted);
    assert_eq!(s.mailbox.folder(rss).unwrap().parent, deleted);
    let moved = s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    assert_eq!(moved["moved"], json!(true), "{moved}");
    assert!(s.mailbox.folder(projects).unwrap().place.is_some());
    let refused: Vec<FolderChangeDone> = graph_mail_request(&s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Move { id, .. } if id == "pr"))
        .map(|change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "the server says no".into() } })
        .collect();
    assert!(!refused.is_empty());
    take(&mut s, account, refused);
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place, f.place_before_move), (None, place, None));
}

/// The refusal of `pr`'s move, as the server would answer it.
fn refuse_projects(s: &mut Session, account: Id) {
    let refused: Vec<FolderChangeDone> = graph_mail_request(s, account)
        .unwrap()
        .changes
        .into_iter()
        .filter(|c| matches!(c, FolderChange::Move { id, .. } if id == "pr"))
        .map(|change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "the server says no".into() } })
        .collect();
    assert!(!refused.is_empty());
    take(s, account, refused);
}

#[test]
fn a_refused_move_of_a_folder_without_a_place_doesnt_take_one_from_its_new_siblings() {
    // #1960: no folder had a place when it moved; its new siblings reordered give it one there,
    // which the refusal doesn't carry back.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    assert!(s.mailbox.folder(projects).unwrap().place.is_some());
    refuse_projects(&mut s, account);
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place, f.place_before_move), (None, None, None));
}

#[test]
fn a_refused_move_goes_back_to_its_rank_after_its_old_siblings_were_reordered() {
    // #1960: the folders it left were put in another order meanwhile; it goes back at the same
    // rank among them, no two sharing a place.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    let rank = s.mailbox.reorder_siblings(projects).iter().position(|f| *f == projects);
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    let first = s.mailbox.reorder_siblings(rss)[0];
    assert_ne!(first, rss);
    s.run("folder.reorder", &json!({"id": rss, "before": first})).unwrap();
    refuse_projects(&mut s, account);
    let siblings = s.mailbox.reorder_siblings(projects);
    assert_eq!(siblings.iter().position(|f| *f == projects), rank);
    let places: Vec<Option<u32>> = siblings.iter().map(|f| s.mailbox.folder(*f).unwrap().place).collect();
    let mut seen = places.clone();
    seen.dedup();
    assert!(places.iter().all(Option::is_some) && seen.len() == places.len(), "{places:?}");
}

#[test]
fn a_folder_moved_back_before_the_server_heard_goes_back_in_its_old_place() {
    // #1960: moved away and back before a run, no move waits; its old place is its own again.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    let place = s.mailbox.folder(projects).unwrap().place;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox);
    s.mailbox.move_folder(projects, inbox).unwrap();
    s.mailbox.move_folder(projects, None).unwrap();
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place, f.place_before_move), (None, place, None));
    let changes = folder_changes(&s.mailbox, account, 10).0;
    assert!(!changes.iter().any(|c| matches!(c, FolderChange::Move { id, .. } if id == "pr")), "{changes:?}");
}

#[test]
fn a_folder_without_a_place_moved_twice_and_refused_goes_back_without_one() {
    // #1960: it had no place when it first moved; its siblings there gave it one before it moved
    // again, and the refusal doesn't carry that one back.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    s.run("folder.delete", &json!({"id": rss})).unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    assert!(s.mailbox.folder(projects).unwrap().place.is_some());
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox);
    s.mailbox.move_folder(projects, inbox).unwrap();
    refuse_projects(&mut s, account);
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place, f.place_before_move, f.move_waiting), (None, None, None, false));
}

#[test]
fn a_listing_with_the_folder_where_it_was_moved_ends_the_wait() {
    // #1960: the server took the move but its answer was lost; the listing shows the folder
    // where it was moved, so nothing is kept to put back.
    let (mut s, account) = session();
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
    s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
    s.run("folder.delete", &json!({"id": projects})).unwrap();
    assert!(s.mailbox.folder(projects).unwrap().move_waiting);
    let mut there = server();
    if let Some(f) = there.iter_mut().find(|f| f.id == "pr") {
        f.parent = "de".into();
    }
    let listing = FolderListing { folders: there, complete: true };
    let result = GraphMailResult { account, email: ACCOUNT_EMAIL.into(), listing: Some(listing), ..Default::default() };
    apply_graph_mail(&mut s, result).unwrap();
    let f = s.mailbox.folder(projects).unwrap();
    assert_eq!((f.parent, f.place_before_move, f.move_waiting), (s.mailbox.folder_of_kind(account, FolderKind::Deleted), None, false));
}

#[test]
fn several_refused_moves_from_one_parent_go_back_in_the_old_order() {
    // #1960: two folders moved away from the top, both refused, in either order: each goes back
    // where it was, before the one that stayed after them.
    for first in ["pr", "rs"] {
        let (mut s, account) = session();
        let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
        let rss = s.mailbox.folder_by_server(account, "rs").unwrap();
        // (One beside them that stays, after them both.)
        s.mailbox.add_folder(account, None, "Zebra").unwrap();
        s.run("folder.reorder", &json!({"id": rss, "before": projects})).unwrap();
        let before = s.mailbox.reorder_siblings(projects);
        s.run("folder.delete", &json!({"id": projects})).unwrap();
        s.run("folder.delete", &json!({"id": rss})).unwrap();
        let mut refused: Vec<FolderChangeDone> = graph_mail_request(&s, account)
            .unwrap()
            .changes
            .into_iter()
            .filter(|c| matches!(c, FolderChange::Move { id, .. } if id == "pr" || id == "rs"))
            .map(|change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "the server says no".into() } })
            .collect();
        assert_eq!(refused.len(), 2);
        refused.sort_by_key(|c| !matches!(&c.change, FolderChange::Move { id, .. } if id == first));
        take(&mut s, account, refused);
        assert_eq!(s.mailbox.reorder_siblings(projects), before, "{first} refused first");
    }
}
