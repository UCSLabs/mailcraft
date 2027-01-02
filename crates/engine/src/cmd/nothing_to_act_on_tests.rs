// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #3774: a command that has nothing to act on is greyed rather than refused once it runs: Print
//! and Save as PDF in Mail with no message selected, and Rename, Move and Delete Folder on a folder
//! that keeps its name and place. A call that names what it acts on runs all the same.

use mailcraft_model::{FolderKind, Id};
use serde_json::{Value, json};

use crate::{CmdError, Module, Session, sample};

const NOW: i64 = 1_791_993_600;
const PRINTS: [&str; 2] = ["file.print", "file.saveAsPdf"];
const FOLDER: [&str; 3] = ["folder.rename", "folder.move", "folder.delete"];

/// The sample mailbox with nothing selected.
fn nothing_selected() -> Session {
    let mut s = Session::at(sample::mailbox(NOW, 0), NOW, 0);
    s.sel = Default::default();
    s
}

fn disabled(s: &mut Session, id: &str, params: &Value) -> bool {
    matches!(s.run(id, params), Err(CmdError::Disabled(_)))
}

#[test]
fn print_waits_for_a_message_in_mail_and_for_nothing_elsewhere() {
    let mut s = nothing_selected();
    for id in PRINTS {
        assert!(!s.enabled(id) && disabled(&mut s, id, &json!({})), "{id} in Mail");
        for module in [Module::Calendar, Module::People, Module::Tasks] {
            s.view.module = module;
            assert!(s.enabled(id), "{id} in {module:?}");
            s.run(id, &json!({})).unwrap_or_else(|e| panic!("{id} in {module:?}: {e}"));
        }
        s.view.module = Module::Mail;
    }
    let first = s.rows()[0].id;
    s.run("mail.select", &json!({"id": first})).unwrap();
    for id in PRINTS {
        assert!(s.enabled(id), "{id} with a message selected");
        s.run(id, &json!({})).unwrap();
    }
}

/// A collapsed group's row stands for no message (#929): there is nothing to print on it.
#[test]
fn print_is_greyed_on_a_collapsed_group() {
    let mut s = nothing_selected();
    let first = s.rows()[0].id;
    s.run("mail.select", &json!({"id": first})).unwrap();
    s.run("view.collapseGroup", &json!({})).unwrap();
    let head = s.rows().iter().find(|r| r.folded.is_some()).unwrap().id;
    s.run("mail.select", &json!({"id": head})).unwrap();
    assert!(s.on_collapsed_group());
    assert!(PRINTS.iter().all(|id| !s.enabled(id)));
}

#[test]
fn a_print_that_names_what_it_prints_runs_with_nothing_selected() {
    let mut s = nothing_selected();
    let message = s.rows()[0].id;
    let contact = s.mailbox.contacts.values().next().unwrap().id;
    for id in PRINTS {
        for params in [
            json!({"id": message}),
            json!({"ids": [message]}),
            json!({"what": "messages", "ids": [message]}),
            json!({"what": "calendar"}),
            json!({"what": "contacts"}),
            json!({"what": "contacts", "ids": [contact]}),
            json!({"what": "tasks"}),
        ] {
            s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
        }
        // Named wrongly, it is refused for what is wrong, not for want of a selection.
        for params in [json!({"ids": [999_999]}), json!({"what": "notes"}), json!({"what": "messages"})] {
            assert!(matches!(s.run(id, &params), Err(e) if !matches!(e, CmdError::Disabled(_))), "{id} {params}");
        }
        assert!(disabled(&mut s, id, &json!({"what": null, "paper": "a4"})), "{id}: only how to print is said");
    }
}

/// On every standard folder the three are greyed, just as the mailbox refuses them there; on a
/// folder the owner made they are not.
#[test]
fn a_folder_that_keeps_its_name_and_place_greys_rename_move_and_delete() {
    let mut s = nothing_selected();
    let folders: Vec<(Id, FolderKind, String)> = s.mailbox.folders.iter().map(|f| (f.id, f.kind, f.name.clone())).collect();
    assert!(folders.iter().any(|f| f.1 == FolderKind::Inbox) && folders.iter().any(|f| f.1 == FolderKind::Custom));
    for (folder, kind, name) in folders {
        s.view.folder = folder;
        let own = kind == FolderKind::Custom;
        for id in FOLDER {
            assert_eq!(s.enabled(id), own, "{id} on {name}");
        }
        // What the buttons say is what the mailbox would do.
        assert_eq!(s.mailbox.clone().rename_folder(folder, "Another name").is_ok(), own, "{name} renamed");
        assert_eq!(s.mailbox.may_move_folder(folder, None).is_ok(), own, "{name} moved");
        assert_eq!(s.mailbox.clone().delete_folder(folder).is_ok(), own, "{name} deleted");
    }
}

#[test]
fn a_folder_named_is_renamed_moved_and_deleted_while_the_inbox_is_in_view() {
    let mut s = nothing_selected();
    let inbox = s.mailbox.inbox().unwrap();
    s.view.folder = inbox;
    let made = s.run("folder.new", &json!({"name": "Harbour", "parent": inbox})).unwrap()["id"].as_u64().unwrap();
    s.view.folder = inbox;
    for id in FOLDER {
        assert!(disabled(&mut s, id, &json!({"name": "Quay", "parent": null})), "{id} on the Inbox");
    }
    s.run("folder.rename", &json!({"id": made, "name": "Quay"})).unwrap();
    s.run("folder.move", &json!({"id": made, "parent": null})).unwrap();
    assert_eq!(s.mailbox.folder(made).map(|f| (f.name.as_str(), f.parent)), Some(("Quay", None)));
    s.run("folder.delete", &json!({"id": made})).unwrap();
    // The Inbox named is refused by name, as before.
    let why = s.run("folder.rename", &json!({"id": inbox, "name": "Mine"})).unwrap_err().to_string();
    assert!(why.ends_with("can't be renamed"), "{why}");
}
