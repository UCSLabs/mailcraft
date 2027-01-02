// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which mailboxes the server itself says are for a standard job ([`designated`]).

use super::*;

fn mailbox(name: &str, flags: &[&str]) -> Mailbox {
    Mailbox { name: name.into(), raw: name.into(), delimiter: Some('/'), flags: flags.iter().map(|f| f.to_string()).collect() }
}

#[test]
fn only_the_inbox_and_a_flagged_mailbox_are_the_servers_word_for_a_job() {
    let list = [
        mailbox("INBOX", &[]),
        mailbox("Spam", &["\\HasNoChildren", "\\Junk"]),
        mailbox("Sent", &[]),
        mailbox("Ablage", &["\\ARCHIVE"]),
        mailbox("Projects", &[]),
    ];
    let theirs: Vec<(&str, bool)> = plan(&list, &[]).into_iter().map(|(m, kind)| (m.name.as_str(), designated(m, kind))).collect();
    assert_eq!(theirs, [("INBOX", true), ("Spam", true), ("Sent", false), ("Ablage", true), ("Projects", false)]);
    // A flag for another job than the one the plan gave isn't it either.
    assert!(!designated(&mailbox("Spam", &["\\Junk"]), FolderKind::Archive));
    assert!(!designated(&mailbox("Spam", &["\\Junk"]), FolderKind::Custom));
}

/// #1700: the junk flag of servers older than RFC 6154 (`\Spam`) marks the junk folder too, and
/// beats a folder merely named so.
#[test]
fn the_older_spam_flag_marks_the_junk_folder() {
    let list = [mailbox("Junk E-mail", &[]), mailbox("Bulk", &["\\Spam"])];
    let kinds: Vec<(&str, FolderKind)> = plan(&list, &[]).into_iter().map(|(m, kind)| (m.name.as_str(), kind)).collect();
    assert_eq!(kinds, [("Bulk", FolderKind::Junk), ("Junk E-mail", FolderKind::Custom)]);
    assert!(designated(&list[1], FolderKind::Junk));
}

fn planned_names(list: &[Mailbox], tied: &[(&str, FolderKind)], others: &Others) -> Vec<(String, FolderKind)> {
    plan_for(list, tied, others).into_iter().map(|(m, kind)| (m.name.clone(), kind)).collect()
}

/// #2854: a view an ordinary folder here follows is still planned, as an ordinary folder: not
/// given a job by its flags or its name. The flags are matched in any case.
#[test]
fn a_followed_view_stays_planned_as_an_ordinary_folder() {
    let list = [
        mailbox("Archive", &["\\aLL"]),
        mailbox("Sent", &["\\flagged", "\\Sent"]),
        mailbox("Junk", &["\\IMPORTANT"]),
        mailbox("Unfollowed", &["\\All"]),
    ];
    let tied = [("Archive", FolderKind::Custom), ("Sent", FolderKind::Custom), ("Junk", FolderKind::Custom)];
    assert_eq!(
        planned_names(&list, &tied, &Others::default()),
        [("Archive", FolderKind::Custom), ("Sent", FolderKind::Custom), ("Junk", FolderKind::Custom)].map(|(n, k)| (n.to_string(), k))
    );
}

/// #2854: Gmail's All Mail, followed by the Archive folder here, is left out as before: the
/// same for every standard job. Where two folders here follow a view, the first says which.
#[test]
fn a_view_a_standard_folder_follows_is_left_out() {
    let list = [mailbox("[Gmail]/All Mail", &["\\All"])];
    for kind in FolderKind::STANDARD {
        let tied = [("[Gmail]/All Mail", kind), ("[Gmail]/All Mail", FolderKind::Custom)];
        assert_eq!(planned_names(&list, &tied, &Others::default()), [], "{kind:?}");
    }
}

/// #2854: a view in another's namespace is left out even when a folder here has its path, such
/// as the one that only holds the folders under it.
#[test]
fn a_view_of_anothers_is_left_out() {
    let list = [mailbox("shared/All", &["\\All"]), mailbox("shared/All/Old", &[])];
    let others = Others { prefixes: vec![("shared/".to_string(), Some('/'))], ..Others::default() };
    assert_eq!(planned_names(&list, &[("shared/All", FolderKind::Custom)], &others), [("shared/All/Old".to_string(), FolderKind::Custom)]);
}

fn space(prefix: &str, delimiter: char) -> Namespace {
    Namespace { prefix: prefix.into(), delimiter: Some(delimiter) }
}

/// Whose each of `list` is and what for, as `ns` says.
fn placed(list: &[Mailbox], ns: &Namespaces) -> Vec<(String, String, FolderKind)> {
    let others = Others::of(ns);
    let places = others.places(&plan_for(list, &[], &others));
    let place = |m: &Mailbox| places.get(m.name.as_str()).cloned().or_else(|| others.place_of(&m.name));
    list.iter().filter_map(|m| place(m).map(|p| (m.name.clone(), p.owner, p.job))).collect()
}

/// #1660: another user's folders are his by the namespace alone, and one of his is for each job.
#[test]
fn another_users_folders_are_told_by_the_namespace() {
    let ns =
        Namespaces { personal: vec![space("", '/')], other_users: vec![space("Users/", '/')], shared: vec![space("Public", '/')], incomplete: false };
    let list = [
        mailbox("Users/ann@example.org/INBOX", &[]),
        mailbox("Users/ann@example.org/Sent", &[]),
        mailbox("Users/ann@example.org/Sent Items", &[]),
        mailbox("Users/ann@example.org/Papierkorb", &["\\Trash"]),
        mailbox("Users/ann@example.org/Trash", &[]),
        mailbox("Users/ann@example.org/Old/Drafts", &[]),
        mailbox("Users/bob@example.org", &[]),
        mailbox("Users/bob@example.org/INBOX/Sent", &[]),
        mailbox("Public/ann@example.org/Sent", &["\\Sent"]),
        mailbox("Users", &[]),
    ];
    let (ann, bob, nobody) = ("ann@example.org", "bob@example.org", "");
    let of = |owner: &str, job| (owner.to_string(), job);
    let found: Vec<(String, FolderKind)> = placed(&list, &ns).into_iter().map(|(_, owner, job)| (owner, job)).collect();
    assert_eq!(
        found,
        [
            of(ann, FolderKind::Custom),
            of(ann, FolderKind::Sent),
            of(ann, FolderKind::Custom),
            of(ann, FolderKind::Deleted),
            of(ann, FolderKind::Custom),
            of(ann, FolderKind::Custom),
            of(bob, FolderKind::Custom),
            of(bob, FolderKind::Sent),
            of(nobody, FolderKind::Custom),
            of(nobody, FolderKind::Custom),
        ]
    );
}

/// A server that parts the levels with a `.` spells an address across two of them: nobody's
/// folders are taken for those of another whose address begins the same, nor for nobody's.
#[test]
fn whose_a_folder_is_isnt_known_when_the_levels_cut_the_address_in_two() {
    let ns = Namespaces { personal: vec![space("", '.')], other_users: vec![space("user.", '.')], ..Default::default() };
    let dotted = |name: &str| Mailbox { delimiter: Some('.'), ..mailbox(name, &[]) };
    let list = [dotted("user.ann@example.org.Trash"), dotted("user.ann@example.com.Trash"), dotted("user.bob.Trash")];
    let found: Vec<(String, FolderKind)> = placed(&list, &ns).into_iter().map(|(_, owner, job)| (owner, job)).collect();
    assert_eq!(found, [("bob".into(), FolderKind::Deleted)]);
}

/// An address with a `.` before its `@` is cut in more than two: what is before the first `.` is no
/// owner, or two people's folders would be one's. A folder whose name has an `@` where no address
/// can be says nothing of that kind, and its owner is known.
#[test]
fn whose_a_folder_is_isnt_known_when_the_levels_cut_the_name_before_the_at_sign() {
    let ns = Namespaces { personal: vec![space("", '.')], other_users: vec![space("user.", '.')], ..Default::default() };
    let dotted = |name: &str| Mailbox { delimiter: Some('.'), ..mailbox(name, &[]) };
    let unknown = ["user.team.ops@example.org.Trash", "user.team.dev@example.org.INBOX", "user.team.a.b@example.org", "user.team.me@home.Old"];
    for name in unknown {
        assert_eq!(placed(&[dotted(name)], &ns), [], "{name}");
    }
    for name in ["user.bob.@home", "user.bob.Mail @ work", "user.bob.Old.notes@", "user.bob.Lists.dev @example"] {
        assert_eq!(placed(&[dotted(name)], &ns), [(name.to_string(), "bob".to_string(), FolderKind::Custom)]);
    }
    // Where the levels aren't parted with a `.`, an address is one level.
    let slashed = Namespaces { personal: vec![space("", '/')], other_users: vec![space("Users/", '/')], ..Default::default() };
    let found = placed(&[mailbox("Users/bob/ops@example.org/Trash", &[])], &slashed);
    assert_eq!(found, [("Users/bob/ops@example.org/Trash".to_string(), "bob".to_string(), FolderKind::Custom)]);
}

/// Whose a folder is isn't known under a prefix others' mailboxes share with everyone's, nor from
/// an answer read in part: neither a wrong owner's nor nobody's.
#[test]
fn what_the_server_doesnt_say_for_sure_is_not_known() {
    let list = [mailbox("Shared/ann@example.org/Sent", &[])];
    let both = Namespaces {
        personal: vec![space("", '/')],
        other_users: vec![space("Shared/", '/')],
        shared: vec![space("Shared/", '/')],
        incomplete: false,
    };
    assert_eq!(placed(&list, &both), []);
    let part = Namespaces { personal: vec![space("", '/')], incomplete: true, ..Default::default() };
    assert_eq!(placed(&list, &part), []);
    // The namespace left out may be a longer one, in which `region` is no owner.
    let list_cut = [mailbox("Users/region/team@example.org/Trash", &[]), mailbox("Users/bob/Trash", &[])];
    let cut = Namespaces { personal: vec![space("", '/')], other_users: vec![space("Users/", '/')], incomplete: true, ..Default::default() };
    assert_eq!(placed(&list_cut, &cut), []);
    assert_eq!(placed(&list, &Namespaces::default()), [("Shared/ann@example.org/Sent".to_string(), String::new(), FolderKind::Custom)]);
}

/// Two owners the mailbox here tells apart (it compares ASCII letters whatever their case, and no
/// others) each have a folder for a job (#1660).
#[test]
fn owners_are_told_apart_as_the_mailbox_here_does() {
    let ns = Namespaces { personal: vec![space("", '/')], other_users: vec![space("Users/", '/')], ..Default::default() };
    let list = [
        mailbox("Users/\u{c4}nne/Trash", &[]),
        mailbox("Users/\u{e4}nne/Trash", &[]),
        mailbox("Users/Bob/Trash", &[]),
        mailbox("Users/bob/Deleted Items", &[]),
    ];
    let jobs: Vec<FolderKind> = placed(&list, &ns).into_iter().map(|(.., job)| job).collect();
    assert_eq!(jobs, [FolderKind::Deleted, FolderKind::Deleted, FolderKind::Deleted, FolderKind::Custom]);
}

/// The longest namespace a folder is in says whose it is (#1660): one everyone shares inside the
/// other users' has no owner, and no level of it is one.
#[test]
fn a_shared_namespace_inside_the_other_users_is_nobodys() {
    let ns = Namespaces {
        personal: vec![space("", '/')],
        other_users: vec![space("Users/", '/')],
        shared: vec![space("Users/Public/", '/')],
        ..Default::default()
    };
    let list = [mailbox("Users/Public/Team/Trash", &["\\Trash"]), mailbox("Users/ann/Trash", &[])];
    let found: Vec<(String, FolderKind)> = placed(&list, &ns).into_iter().map(|(_, owner, job)| (owner, job)).collect();
    assert_eq!(found, [(String::new(), FolderKind::Custom), ("ann".into(), FolderKind::Deleted)]);
}

/// Other users' mailboxes without levels say no owner; a prefix that isn't plain ASCII does, as
/// the folders' names are spelt here.
#[test]
fn an_owner_is_read_where_the_levels_say_one() {
    let flat = Namespace { prefix: "~".into(), delimiter: None };
    let ns = Namespaces { personal: vec![space("", '/')], other_users: vec![flat, space("Geteilte Postf&AOQ-cher/", '/')], ..Default::default() };
    let shared = Mailbox { raw: "Geteilte Postf&AOQ-cher/ann/Trash".into(), ..mailbox("Geteilte Postf\u{e4}cher/ann/Trash", &[]) };
    let list = [Mailbox { delimiter: None, ..mailbox("~ann", &[]) }, shared];
    let found: Vec<(String, FolderKind)> = placed(&list, &ns).into_iter().map(|(_, owner, job)| (owner, job)).collect();
    assert_eq!(found, [("ann".to_string(), FolderKind::Deleted)]);
}

/// The account's own namespace inside the other users' decides for what is in it (#1660), and the
/// folders the server flags there have their jobs; others' inside that one are others' still.
#[test]
fn ones_own_namespace_inside_the_other_users_is_nobody_elses() {
    let ns = Namespaces { personal: vec![space("", '/'), space("Users/me/", '/')], other_users: vec![space("Users/", '/')], ..Default::default() };
    let list = [mailbox("Users/me/Projects", &[]), mailbox("Users/me/Trash", &["\\Trash"]), mailbox("Users/ann/Trash", &[])];
    let mailboxes = [
        mailbox("Users/me/Trash", &["\\Trash"]),
        mailbox("Users/me/Gesendet", &["\\Sent"]),
        mailbox("Users/ann/Drafts", &["\\Drafts"]),
        mailbox("Users/me/Public/Junk", &["\\Junk"]),
        mailbox("Users/me", &["\\Archive"]),
    ];
    let public = Namespaces { shared: vec![space("Users/me/Public/", '/')], ..ns.clone() };
    let jobs: Vec<FolderKind> = {
        let planned = planned_names(&mailboxes, &[], &Others::of(&public));
        mailboxes.iter().map(|m| planned.iter().find(|(name, _)| *name == m.name).unwrap().1).collect()
    };
    assert_eq!(jobs, [FolderKind::Deleted, FolderKind::Sent, FolderKind::Custom, FolderKind::Custom, FolderKind::Archive]);
    let found: Vec<(String, FolderKind)> = placed(&list, &ns).into_iter().map(|(_, owner, job)| (owner, job)).collect();
    assert_eq!(found, [(String::new(), FolderKind::Custom), (String::new(), FolderKind::Custom), ("ann".into(), FolderKind::Deleted)]);
}
