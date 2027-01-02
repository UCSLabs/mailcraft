// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `folder.setIcon`: a folder's icon in the folder pane and its colour, kept here alone.

use mailcraft_model::{AccountKind, FolderIcon, FolderIconColor, FolderKind, Id, Rgb};
use serde_json::{Value, json};

use super::folder::shown_icon;
use crate::Session;
use crate::agent::{self, Access};

fn session(kind: &str) -> (Session, Id, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": "a@example.org", "kind": kind})).unwrap()["id"].as_u64().unwrap();
    let id = s.run("folder.new", &json!({"name": "Templates", "account": account, "parent": null})).unwrap()["id"].as_u64().unwrap();
    (s, account, id)
}

fn icon(s: &Session, id: Id) -> FolderIcon {
    shown_icon(s, s.mailbox.folder(id).unwrap())
}

fn set(s: &mut Session, params: Value) -> Value {
    s.run("folder.setIcon", &params).unwrap_or_else(|e| panic!("{params}: {e}"))
}

#[test]
fn an_icon_and_a_colour_are_chosen_and_let_go_of() {
    let (mut s, _, id) = session("imap");
    assert_eq!(icon(&s, id), FolderIcon::Templates, "by its name");
    let answer = set(&mut s, json!({"id": id, "icon": "star"}));
    assert_eq!(answer, json!({"id": id, "icon": "star", "automatic": false, "color": "account"}));
    let answer = set(&mut s, json!({"id": id, "color": "#2e8b57"}));
    assert_eq!(answer, json!({"id": id, "icon": "star", "automatic": false, "color": "#2E8B57"}), "the icon stays");
    // Renamed, a chosen icon stays; let go of, it goes with the new name.
    s.run("folder.rename", &json!({"id": id, "name": "Spam"})).unwrap();
    assert_eq!(icon(&s, id), FolderIcon::Star);
    let answer = set(&mut s, json!({"id": id, "icon": null, "color": null}));
    assert_eq!(answer, json!({"id": id, "icon": "junk", "automatic": true, "color": "account"}));
}

#[test]
fn what_makes_no_sense_is_refused_and_changes_nothing() {
    let (mut s, _, id) = session("imap");
    let before = s.mailbox.folder(id).cloned();
    for params in [
        json!({"id": id}),
        json!({"id": id, "icon": "hologram"}),
        json!({"id": id, "icon": 3}),
        json!({"id": id, "icon": "star", "color": "greenish"}),
        json!({"id": id, "color": [1, 2, 3]}),
        json!({"id": 999_999, "icon": "star"}),
        json!({"id": null, "icon": "star"}),
    ] {
        assert!(s.run("folder.setIcon", &params).is_err(), "{params}");
    }
    assert_eq!(s.mailbox.folder(id).cloned(), before);
}

/// An online archive's folders aren't written to the mailbox's file, so a choice for one would be
/// gone at the next start: it is refused, not lost later.
#[test]
fn an_online_archives_folders_keep_none() {
    let (mut s, account, _) = session("local");
    s.mailbox.account_mut(account).unwrap().kind = AccountKind::Exchange;
    let archive = s.mailbox.add_archive(account).unwrap();
    let id = s.mailbox.add_folder(archive, None, "2019").unwrap();
    let before = s.mailbox.folder(id).cloned().unwrap();
    for params in [json!({"id": id, "icon": "star"}), json!({"id": id, "color": "text"}), json!({"id": id, "icon": null})] {
        assert!(s.run("folder.setIcon", &params).is_err(), "{params}");
    }
    assert_eq!(s.mailbox.folder(id), Some(&before));
    assert!(s.mailbox.for_disk().folder(id).is_none(), "why: it isn't kept");
}

/// For every kind of account, a Microsoft one's own way of undoing among them: Undo puts both
/// back, Redo sets them again, and nothing waits to go to a server.
#[test]
fn undo_puts_them_back_and_no_server_hears_of_it() {
    for kind in ["imap", "local", "microsoft"] {
        let (mut s, account, _) = session(kind);
        let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let waiting = (s.mailbox.pending.clone(), s.mailbox.queued.clone());
        set(&mut s, json!({"id": inbox, "icon": "work", "color": "#010203"}));
        assert_eq!((s.mailbox.pending.clone(), s.mailbox.queued.clone()), waiting, "{kind}");
        let now = |s: &Session| s.mailbox.folder(inbox).map(|f| (f.icon, f.icon_color)).unwrap();
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(now(&s), (None, FolderIconColor::Account), "{kind}");
        s.run("edit.redo", &json!({})).unwrap();
        assert_eq!(now(&s), (Some(FolderIcon::Work), FolderIconColor::Custom(Rgb(1, 2, 3))), "{kind}");
    }
}

/// It names every icon there is, and an agent needs no say-so for it, as for a folder's place.
#[test]
fn the_command_says_every_icon() {
    let (s, _, _) = session("imap");
    let spec = s.registry.get("folder.setIcon").unwrap();
    for icon in FolderIcon::ALL {
        assert!(spec.params.contains(&format!("\"{}\"", icon.code())), "{icon:?}");
    }
    assert_eq!(agent::access("folder.setIcon"), Some(Access::Safe));
}
