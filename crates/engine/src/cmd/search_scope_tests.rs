// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #493: where a search looks: the folder in view, it and its subfolders, the mailbox in view
//! (its account), or every mailbox.

use mailcraft_model::{FolderKind, Id, Message};
use serde_json::{Value, json};

use crate::Session;

/// Two local accounts, each with its standard folders, and in the first a folder under its
/// Inbox and one under that.
struct Two {
    s: Session,
    inbox: Id,
    under: Id,
    deeper: Id,
    other_inbox: Id,
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn id_of(v: &Value) -> Id {
    v["id"].as_u64().unwrap()
}

fn two() -> Two {
    let mut s = Session::empty();
    let first = id_of(&run(&mut s, "account.add", json!({"email": "ada@example.org"})));
    let second = id_of(&run(&mut s, "account.add", json!({"email": "bob@example.net"})));
    let inbox = s.mailbox.folder_of_kind(first, FolderKind::Inbox).unwrap();
    let other_inbox = s.mailbox.folder_of_kind(second, FolderKind::Inbox).unwrap();
    let under = id_of(&run(&mut s, "folder.new", json!({"name": "Projects", "parent": inbox})));
    let deeper = id_of(&run(&mut s, "folder.new", json!({"name": "Atlas", "parent": under})));
    run(&mut s, "folder.select", json!({"id": inbox}));
    Two { s, inbox, under, deeper, other_inbox }
}

fn put(s: &mut Session, folder: Id, subject: &str) -> Id {
    let m = Message { folder, subject: subject.into(), date: 1_790_000_000, ..Default::default() };
    s.mailbox.add_message(m).unwrap()
}

/// What a search for `query` with `scope` lists, by subject, A to Z.
fn found(s: &mut Session, query: &str, scope: &str) -> Vec<String> {
    run(s, "view.search", json!({"query": query, "scope": scope}));
    let ids: Vec<Id> = s.rows().iter().flat_map(|r| r.members.clone()).collect();
    let mut subjects: Vec<String> = ids.iter().filter_map(|id| s.mailbox.message(*id)).map(|m| m.subject.clone()).collect();
    subjects.sort();
    subjects
}

#[test]
fn subfolders_finds_mail_under_the_folder_in_view_and_current_folder_does_not() {
    let mut t = two();
    let s = &mut t.s;
    put(s, t.inbox, "budget in the inbox");
    put(s, t.under, "budget in projects");
    put(s, t.deeper, "budget in atlas");
    put(s, t.other_inbox, "budget elsewhere");
    assert_eq!(found(s, "budget", "folder"), ["budget in the inbox"]);
    assert_eq!(found(s, "budget", "subfolders"), ["budget in atlas", "budget in projects", "budget in the inbox"]);
    assert_eq!(s.view.scope, crate::Scope::Subfolders);
    // From the folder under the Inbox: it and what is under it, not the Inbox above.
    run(s, "folder.select", json!({"id": t.under}));
    assert_eq!(found(s, "budget", "subfolders"), ["budget in atlas", "budget in projects"]);
    // With nothing to look for the list is the folder's own, whatever the scope says.
    assert_eq!(found(s, "", "subfolders"), ["budget in projects"]);
}

#[test]
fn current_mailbox_finds_mail_in_every_folder_of_its_account_and_none_of_another() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let other_sent = s.mailbox.folder_of_kind(s.mailbox.folder(t.other_inbox).unwrap().account, FolderKind::Sent).unwrap();
    put(s, t.inbox, "lunch in the inbox");
    put(s, t.deeper, "lunch in atlas");
    put(s, sent, "lunch sent");
    put(s, t.other_inbox, "lunch elsewhere");
    put(s, other_sent, "lunch sent elsewhere");
    let ours = ["lunch in atlas", "lunch in the inbox", "lunch sent"];
    assert_eq!(found(s, "lunch", "mailbox"), ours);
    // From any folder of the account, the same.
    run(s, "folder.select", json!({"id": t.under}));
    assert_eq!(found(s, "lunch", "mailbox"), ours);
    // From the other account's, its own.
    run(s, "folder.select", json!({"id": t.other_inbox}));
    assert_eq!(found(s, "lunch", "mailbox"), ["lunch elsewhere", "lunch sent elsewhere"]);
    assert_eq!(found(s, "lunch", "everywhere").len(), 5);
}

#[test]
fn current_mailbox_leaves_out_deleted_items_and_junk_as_all_mailboxes_does() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let junk = s.mailbox.folder_of_kind(account, FolderKind::Junk).unwrap();
    let under_deleted = id_of(&run(s, "folder.new", json!({"name": "Old", "parent": deleted})));
    put(s, t.inbox, "report kept");
    put(s, deleted, "report deleted");
    put(s, under_deleted, "report deleted long ago");
    put(s, junk, "report junk");
    assert_eq!(found(s, "report", "mailbox"), ["report kept"]);
    assert_eq!(found(s, "report", "everywhere"), ["report kept"]);
    // Looked for in Deleted Items itself, they are found.
    run(s, "folder.select", json!({"id": deleted}));
    assert_eq!(found(s, "report", "subfolders"), ["report deleted", "report deleted long ago"]);
}

/// #3393: with `searchDeleted`, a search of a mailbox or of every mailbox looks in Deleted Items and
/// what is under it too, and still not in Junk E-mail, wherever that is. The list in view follows at once.
#[test]
fn a_search_of_a_mailbox_or_of_all_looks_in_deleted_items_when_the_owner_says_so() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let junk = s.mailbox.folder_of_kind(account, FolderKind::Junk).unwrap();
    let under_deleted = id_of(&run(s, "folder.new", json!({"name": "Old", "parent": deleted})));
    let under_junk = id_of(&run(s, "folder.new", json!({"name": "Worse", "parent": junk})));
    let other = s.mailbox.folder(t.other_inbox).unwrap().account;
    let other_deleted = s.mailbox.folder_of_kind(other, FolderKind::Deleted).unwrap();
    put(s, t.inbox, "report kept");
    put(s, deleted, "report deleted");
    put(s, under_deleted, "report deleted long ago");
    put(s, junk, "report junk");
    put(s, under_junk, "report junk below");
    put(s, other_deleted, "report deleted elsewhere");
    let subjects = |s: &mut Session| {
        let rows = s.rows();
        let mut names: Vec<String> = rows.iter().filter_map(|r| s.mailbox.message(r.id)).map(|m| m.subject.clone()).collect();
        names.sort();
        names
    };
    let ours = ["report deleted", "report deleted long ago", "report kept"];
    assert_eq!(found(s, "report", "mailbox"), ["report kept"]);
    assert_eq!(run(s, "file.options", json!({"searchDeleted": true}))["searchDeleted"], true);
    assert_eq!(subjects(s), ours, "the search in view, without being run again");
    assert_eq!(found(s, "report", "everywhere"), ["report deleted", "report deleted elsewhere", "report deleted long ago", "report kept"]);
    // A folder's own search is what it was.
    assert_eq!(found(s, "report", "folder"), ["report kept"]);
    // Off again: what is selected in Deleted Items leaves with its row.
    found(s, "report", "mailbox");
    let gone = s.mailbox.messages.values().find(|m| m.subject == "report deleted").unwrap().id;
    run(s, "mail.select", json!({"id": gone}));
    assert_eq!(s.sel.messages, [gone]);
    run(s, "file.options", json!({"searchDeleted": false}));
    assert_eq!(subjects(s), ["report kept"]);
    assert!(!s.sel.messages.contains(&gone));
    // Kept with the settings, and written only when it is on.
    assert!(serde_json::to_value(&s.prefs).unwrap().get("searchDeleted").is_none());
    assert!(serde_json::from_value::<crate::Prefs>(json!({"searchDeleted": true})).unwrap().search_deleted);
}

/// #3393: what was just deleted is still listed, and the selection goes on to something else, so
/// that a second Delete never takes it for good.
#[test]
fn after_a_delete_the_selection_leaves_the_message_deleted() {
    let mut t = two();
    let s = &mut t.s;
    run(s, "file.options", json!({"searchDeleted": true}));
    let id = |s: &Session, subject: &str| s.mailbox.messages.values().find(|m| m.subject == subject).unwrap().id;
    put(s, t.inbox, "report one");
    put(s, t.inbox, "report two");
    found(s, "report", "mailbox");
    let last = s.rows().last().unwrap().id;
    run(s, "mail.select", json!({"id": last}));
    assert_eq!(run(s, "mail.delete", json!({}))["permanently"], 0);
    assert_eq!(s.rows().len(), 2, "still found");
    assert_eq!(s.sel.messages.len(), 1);
    assert!(!s.sel.messages.contains(&last));
    assert_eq!(run(s, "mail.delete", json!({}))["permanently"], 0);
    assert!(s.sel.messages.is_empty(), "both are deleted: {:?}", s.sel.messages);
    assert!(s.mailbox.message(id(s, "report one")).is_some() && s.mailbox.message(id(s, "report two")).is_some());
}

/// #3393: in Deleted Items itself, with no search or with one of that folder alone, Delete goes on to
/// the next message as before, whatever searches of the mailbox look in.
#[test]
fn in_deleted_items_itself_the_selection_goes_on_after_a_delete() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    run(s, "file.options", json!({"searchDeleted": true}));
    for n in 0..4 {
        put(s, deleted, &format!("report {n}"));
    }
    run(s, "folder.select", json!({"id": deleted}));
    for (query, scope) in [("", "mailbox"), ("report", "folder")] {
        run(s, "view.search", json!({"query": query, "scope": scope}));
        let first = s.rows()[0].id;
        run(s, "mail.select", json!({"id": first}));
        assert_eq!(run(s, "mail.delete", json!({}))["permanently"], 1);
        let next = s.rows()[0].id;
        assert_eq!(s.sel.messages, [next], "search {query:?}");
    }
}

/// #3393: a conversation found with a deleted message in it: Delete takes the others to Deleted
/// Items, and leaves the one there alone.
#[test]
fn deleting_a_found_conversation_leaves_its_deleted_messages() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    put(s, t.inbox, "Re: report");
    put(s, deleted, "report");
    s.view.conversations = true;
    run(s, "file.options", json!({"searchDeleted": true}));
    found(s, "report", "mailbox");
    let rows = s.rows();
    assert_eq!((rows.len(), rows[0].members.len()), (1, 2));
    run(s, "mail.select", json!({"id": rows[0].id}));
    let kept = s.mailbox.messages.values().find(|m| m.folder == t.inbox).unwrap().id;
    assert_eq!(s.acting_on(), [kept]);
    assert_eq!(run(s, "mail.delete", json!({})), json!({"deleted": 1, "permanently": 0}));
    assert_eq!(s.mailbox.messages.values().filter(|m| m.folder == deleted).count(), 2);
    assert!(s.sel.messages.is_empty(), "{:?}", s.sel.messages);
    // All of it deleted, Delete on it is for good, as in Deleted Items.
    let row = s.rows()[0].id;
    run(s, "mail.select", json!({"id": row}));
    assert_eq!(s.acting_on().len(), 2);
}

/// #3393: a deleted message picked by its own row, under its open conversation, stays selected when
/// another of the conversation is deleted.
#[test]
fn a_deleted_message_picked_by_its_own_row_stays_selected() {
    let mut t = two();
    let s = &mut t.s;
    let account = s.mailbox.folder(t.inbox).unwrap().account;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let live = put(s, t.inbox, "Re: report");
    let binned = put(s, deleted, "report");
    s.view.conversations = true;
    run(s, "file.options", json!({"searchDeleted": true}));
    found(s, "report", "mailbox");
    let head = s.rows()[0].id;
    run(s, "mail.expandConversation", json!({"id": head}));
    let copy = s.rows().iter().find(|r| r.id == binned && r.under.is_some()).unwrap().copy;
    run(s, "mail.select", json!({"id": binned, "copy": copy}));
    assert!(s.sel.whole.is_empty(), "its own row, not the conversation's");
    run(s, "mail.delete", json!({"ids": [live]}));
    assert_eq!(s.mailbox.message(live).unwrap().folder, deleted);
    assert_eq!(s.sel.messages, [binned]);
}

#[test]
fn view_search_refuses_a_scope_it_does_not_know() {
    let mut t = two();
    let s = &mut t.s;
    run(s, "view.search", json!({"query": "budget", "scope": "mailbox"}));
    for scope in ["", "Subfolder", "account", "all", "MAILBOX ", "folders"] {
        let refused = s.run("view.search", &json!({"query": "lunch", "scope": scope}));
        assert!(refused.is_err(), "{scope:?}");
        // A refused search leaves the one before as it was.
        assert_eq!((s.view.search.as_str(), s.view.scope), ("budget", crate::Scope::Mailbox), "{scope:?}");
    }
    for (code, scope) in [
        ("folder", crate::Scope::Folder),
        ("subfolders", crate::Scope::Subfolders),
        ("mailbox", crate::Scope::Mailbox),
        ("everywhere", crate::Scope::Everywhere),
    ] {
        assert_eq!(run(s, "view.search", json!({"query": "budget", "scope": code}))["scope"], code);
        assert_eq!(s.view.scope, scope);
    }
    // Clearing the search goes back to the folder in view.
    run(s, "view.search", json!({"query": "budget", "scope": "subfolders"}));
    run(s, "view.clearSearch", json!({}));
    assert_eq!(s.view.scope, crate::Scope::Folder);
}

/// An online archive (#1818) is a mailbox of its own: Current Mailbox in it searches it alone, in
/// its owner's mailbox searches that alone, and All Mailboxes searches both.
#[test]
fn the_online_archive_is_searched_as_a_mailbox_of_its_own() {
    let mut s = Session::empty();
    let owner = id_of(&run(
        &mut s,
        "account.add",
        json!({"email": "ada@corp.example", "kind": "exchange", "ews": {"url": "https://mail.corp.example/EWS/Exchange.asmx"}}),
    ));
    let archive = s.mailbox.add_archive(owner).unwrap();
    let old = s.mailbox.add_folder(archive, None, "2019").unwrap();
    let inbox = s.mailbox.folder_of_kind(owner, FolderKind::Inbox).unwrap();
    for (folder, subject) in [(inbox, "report this year"), (old, "report 2019")] {
        let m = Message {
            folder,
            account: s.mailbox.folder(folder).unwrap().account,
            subject: subject.into(),
            date: 1_790_000_000,
            ..Default::default()
        };
        s.mailbox.add_message(m).unwrap();
    }
    run(&mut s, "folder.select", json!({"id": old}));
    assert_eq!(found(&mut s, "report", "mailbox"), ["report 2019"]);
    assert_eq!(found(&mut s, "report", "everywhere"), ["report 2019", "report this year"]);
    run(&mut s, "view.search", json!({"query": ""}));
    run(&mut s, "folder.select", json!({"id": inbox}));
    assert_eq!(found(&mut s, "report", "mailbox"), ["report this year"]);
}
