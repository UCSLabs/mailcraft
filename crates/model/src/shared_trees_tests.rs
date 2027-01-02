// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1496: the mailboxes shared with an IMAP account, each on its own: which they are, what they
//! are called, and the order of the folders in them.

use crate::{Account, AccountKind, Folder, FolderKind, Id, Mailbox, SharedPlace, shared_name};

fn mailbox() -> (Mailbox, Id) {
    let mut mb = Mailbox::default();
    let account = imap(&mut mb, "grace@example.org");
    (mb, account)
}

fn imap(mb: &mut Mailbox, email: &str) -> Id {
    mb.add_account(Account { email: email.into(), kind: AccountKind::Imap, ..Default::default() })
}

/// The folder of the path `path` on the server, under `parent`, in the mailbox of `owner` (empty:
/// nobody's) for `job` there. A level that holds only folders when `level`.
fn add(mb: &mut Mailbox, account: Id, parent: Option<Id>, path: &str, owner: &str, job: FolderKind, level: bool) -> Id {
    let name = path.rsplit('/').next().unwrap();
    let id = mb.add_folder_free(account, parent, name).unwrap();
    let f = mb.folder_mut(id).unwrap();
    (f.remote, f.theirs, f.holds_only) = (path.into(), Some(true), level);
    f.shared_place = Some(SharedPlace { owner: owner.into(), job });
    id
}

/// The top level of the namespace of other users.
fn namespace(mb: &mut Mailbox, account: Id) -> Id {
    add(mb, account, None, "Shared Folders", "", FolderKind::Custom, true)
}

/// A mailbox of `owner` with the standard folders, in no order: its level.
fn share(mb: &mut Mailbox, account: Id, namespace: Id, owner: &str) -> Id {
    let path = format!("Shared Folders/{owner}");
    let top = add(mb, account, Some(namespace), &path, owner, FolderKind::Custom, true);
    for (name, job) in [
        ("Archive", FolderKind::Archive),
        ("Bin", FolderKind::Deleted),
        ("Projects", FolderKind::Custom),
        ("Drafts", FolderKind::Drafts),
        ("INBOX", FolderKind::Custom),
        ("Junk Mail", FolderKind::Junk),
        ("Outbox", FolderKind::Custom),
        ("Sent Items", FolderKind::Sent),
    ] {
        add(mb, account, Some(top), &format!("{path}/{name}"), owner, job, false);
    }
    top
}

fn names(mb: &Mailbox, ids: &[Id]) -> Vec<String> {
    ids.iter().map(|id| mb.folder(*id).unwrap().name.clone()).collect()
}

#[test]
fn a_mailbox_leads_with_its_inbox_and_standard_folders() {
    let (mut mb, account) = mailbox();
    let ns = namespace(&mut mb, account);
    let team = share(&mut mb, account, ns, "team@example.org");
    let before = mb.clone();
    let found = mb.shared_trees();
    assert_eq!(found.mailboxes.len(), 1);
    let m = &found.mailboxes[0];
    assert_eq!((m.id, m.account, m.owner.as_str()), (team, account, "team@example.org"));
    assert_eq!(m.name(), ("Team".to_string(), "example.org".to_string()));
    let rows = names(&mb, &m.first);
    assert_eq!(rows, ["INBOX", "Drafts", "Sent Items", "Bin", "Junk Mail", "Outbox", "Archive", "Projects"]);
    // The level is no row, nor the one above it; the account's own folders are not apart.
    assert!(found.is_top(team) && found.is_apart(team) && found.is_apart(ns) && !m.first.contains(&team));
    let own = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
    assert!(!found.is_apart(own) && found.of(own).is_none() && !found.leads(own));
    let inside = |name: &str| mb.folders.iter().find(|f| f.name == name && f.parent == Some(team)).unwrap().id;
    let (projects, archive) = (inside("Projects"), inside("Archive"));
    assert!(found.leads(m.first[0]) && found.leads(m.first[5]) && !found.leads(projects));
    // What isn't standard follows in the order the owner gave it.
    assert!(mb.reorder_folder(projects, Some(archive)).unwrap());
    assert_eq!(names(&mb, &mb.shared_trees().mailboxes[0].first)[6..], ["Projects", "Archive"]);
    // Nothing of the mailbox itself is changed by looking.
    assert_eq!(before.folders.len(), mb.folders.len());
    assert_eq!(before.folder(team).unwrap().name, "team@example.org");
}

#[test]
fn an_inbox_is_only_the_one_right_in_the_mailbox() {
    let folder = |name: &str, remote: &str, owner: &str| Folder {
        name: name.into(),
        remote: remote.into(),
        shared_place: Some(SharedPlace { owner: owner.into(), job: FolderKind::Custom }),
        ..Default::default()
    };
    let team = "team@example.org";
    assert!(folder("INBOX", "Shared Folders/team@example.org/INBOX", team).is_shared_inbox());
    assert!(folder("Inbox", "shared.team.Inbox", "team").is_shared_inbox());
    for (name, remote, owner) in [
        ("INBOX", "Shared Folders/team@example.org/Old/INBOX", team),
        ("INBOX", "Shared Folders/xteam@example.org/INBOX", team),
        ("INBOX", "INBOX", team),
        ("INBOX", "", team),
        ("INBOX", "Shared Folders/team@example.org/INBOX", ""),
        ("INBOX", "\u{e9}\u{e9}\u{e9}", team),
        ("Post", "Shared Folders/team@example.org/INBOX", team),
        ("INBOX", "Shared Folders/team@example.orgINBOX", team),
    ] {
        assert!(!folder(name, remote, owner).is_shared_inbox(), "{remote} of {owner:?}");
    }
}

#[test]
fn each_owner_and_each_account_has_its_own() {
    let (mut mb, first) = mailbox();
    let second = imap(&mut mb, "alan@example.net");
    let (a, b) = (namespace(&mut mb, first), namespace(&mut mb, second));
    let events = share(&mut mb, first, a, "events@example.org");
    let other = share(&mut mb, first, a, "support@example.net");
    let support = share(&mut mb, first, a, "support@example.org");
    let again = share(&mut mb, second, b, "events@example.org");
    let found = mb.shared_trees();
    let ids = |account: Id| found.with(account).map(|(_, m)| m.id).collect::<Vec<_>>();
    assert_eq!(ids(first), [events, other, support]);
    assert_eq!(ids(second), [again]);
    for (n, m) in found.mailboxes.iter().enumerate() {
        assert!(m.first.iter().all(|f| found.index_of(*f) == Some(n) && mb.folder(*f).unwrap().account == m.account));
        assert_eq!(m.first.len(), 8);
    }
    // Two of one name are told apart by the whole address, away from their folders.
    let label = |id: Id| mb.shared_mailbox_label(mb.folder(id).unwrap());
    assert_eq!(label(support).as_deref(), Some("support@example.org"));
    assert_eq!(label(other).as_deref(), Some("support@example.net"));
    assert_eq!(label(events).as_deref(), Some("Events"));
    assert_eq!(label(a), None);
}

#[test]
fn a_folder_everyone_shares_stays_where_it_is() {
    let (mut mb, account) = mailbox();
    let ns = namespace(&mut mb, account);
    // Nobody's alone: nothing is apart.
    let notices = add(&mut mb, account, Some(ns), "Shared Folders/Notices", "", FolderKind::Custom, false);
    assert_eq!(mb.shared_trees(), Default::default());
    // Beside a mailbox: the level above them both stays, for its sake.
    let team = share(&mut mb, account, ns, "team@example.org");
    let found = mb.shared_trees();
    assert!(found.is_apart(team) && !found.is_apart(ns) && !found.is_apart(notices));
    // A file from an earlier version doesn't say whose they are: as before.
    for f in &mut mb.folders {
        f.shared_place = None;
    }
    assert_eq!(mb.shared_trees(), Default::default());
}

#[test]
fn what_is_made_in_a_mailbox_and_what_a_server_spells_otherwise_is_in_it() {
    let (mut mb, account) = mailbox();
    let ns = namespace(&mut mb, account);
    let team = share(&mut mb, account, ns, "team@example.org");
    // Made here: the server has said nothing of it yet.
    let projects = mb.folders.iter().find(|f| f.name == "Projects").unwrap().id;
    let made = mb.add_folder(account, Some(projects), "North").unwrap();
    let capital = add(&mut mb, account, Some(team), "Shared Folders/Team@Example.org/Zoo", "Team@Example.org", FolderKind::Custom, false);
    let found = mb.shared_trees();
    assert_eq!(found.mailboxes.len(), 1);
    assert_eq!((found.index_of(made), found.index_of(capital)), (Some(0), Some(0)));
    assert!(found.mailboxes[0].first.contains(&capital) && !found.mailboxes[0].first.contains(&made));
}

/// Some servers have the mailbox's own level be its Inbox: it holds mail, so it has a row.
#[test]
fn a_level_that_holds_mail_is_a_row_and_one_the_server_leaves_out_is_not_missed() {
    let (mut mb, account) = mailbox();
    let ns = add(&mut mb, account, None, "user", "", FolderKind::Custom, true);
    let team = add(&mut mb, account, Some(ns), "user/team", "team", FolderKind::Custom, false);
    let sent = add(&mut mb, account, Some(team), "user/team/Sent", "team", FolderKind::Sent, false);
    // Without its level: each of its folders at the top, as the listing has them.
    let alone = add(&mut mb, account, None, "user/crew/Sent", "crew", FolderKind::Sent, false);
    let more = add(&mut mb, account, None, "user/crew/Post", "crew", FolderKind::Custom, false);
    let found = mb.shared_trees();
    assert_eq!(found.of(team).map(|m| m.first.clone()), Some(vec![team, sent]));
    assert_eq!(found.of(alone).map(|m| m.first.clone()), Some(vec![alone, more]));
    assert_eq!(found.of(alone).map(|m| m.name()), Some(("Crew".into(), String::new())));
}

#[test]
fn a_name_is_fit_to_be_shown() {
    let name = |owner: &str| shared_name(owner);
    assert_eq!(name("support@example.org"), ("Support".into(), "example.org".into()));
    assert_eq!(name("\u{e9}lan@example.org"), ("\u{c9}lan".into(), "example.org".into()));
    assert_eq!(name("crew"), ("Crew".into(), String::new()));
    assert_eq!(name("@example.org"), ("@example.org".into(), String::new()));
    assert_eq!(name("odd@name@example.org"), ("Odd@name".into(), "example.org".into()));
    // Neither direction overrides nor line breaks, and no longer than fits.
    let (n, d) = name("te\u{202e}am\r\n@exam\u{0}ple.org");
    assert!(!n.contains(['\u{202e}', '\r', '\n']) && !d.contains('\0'), "{n:?} {d:?}");
    let (n, d) = name(&format!("{}@{}", "a".repeat(100_000), "b".repeat(100_000)));
    assert!(n.chars().count() <= 240 && d.chars().count() <= 240);
}

/// A file may say anything: a tree in a circle, a mailbox in another, thousands of levels.
#[test]
fn a_tangled_or_deep_tree_ends() {
    let (mut mb, account) = mailbox();
    let place = |owner: &str| Some(SharedPlace { owner: owner.into(), job: FolderKind::Custom });
    let push = |mb: &mut Mailbox, id: Id, parent: Option<Id>, owner: &str| {
        let remote = format!("Shared Folders/{owner}/{id}");
        mb.folders.push(Folder { id, account, parent, name: id.to_string(), remote, shared_place: place(owner), ..Default::default() });
    };
    push(&mut mb, 9001, Some(9002), "team@example.org");
    push(&mut mb, 9002, Some(9001), "team@example.org");
    push(&mut mb, 9003, Some(9003), "crew@example.org");
    // One in another's, and a parent in no account of its own.
    push(&mut mb, 9004, None, "events@example.org");
    push(&mut mb, 9005, Some(9004), "post@example.org");
    push(&mut mb, 9006, Some(77_777), "post@example.org");
    for n in 0..5_000 {
        push(&mut mb, 10_000 + n, Some(if n == 0 { 9004 } else { 9_999 + n }), "events@example.org");
    }
    let found = mb.shared_trees();
    let owners: Vec<&str> = found.mailboxes.iter().map(|m| m.owner.as_str()).collect();
    assert_eq!(owners.len(), 2, "{owners:?}");
    assert_eq!(found.of(14_999).map(|m| m.owner.as_str()), Some("events@example.org"));
    assert_eq!(found.of(9005).map(|m| m.first.len()), Some(2));
    assert!(found.of(9001).is_none() && found.of(9003).is_none());
}
