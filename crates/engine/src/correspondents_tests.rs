// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use mailcraft_i18n::{Lang, test_support};
use mailcraft_model::{Account, Address, Body, Contact, CorrespondentGroup, FolderKind, Id, Labeled, Mailbox, Message};
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::correspondents::{messages_for, paginate_latest, summaries};
use crate::{CmdError, Filter, Session};

thread_local! {
    pub(crate) static TIMELINE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn ts(day: u8, hour: u8, min: u8) -> i64 {
    DateTime::new(Date::new(2026, 11, day).unwrap(), hour, min, 0).unwrap().to_timestamp(0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn add_msg(mb: &mut Mailbox, folder: Id, from: (&str, &str), to: &[(&str, &str)], subject: &str, when: i64, text: &str, read: bool) -> Id {
    let m = Message {
        folder,
        from: Address::new(from.0, from.1),
        to: to.iter().map(|p| Address::new(p.0, p.1)).collect(),
        subject: subject.into(),
        date: when,
        received: when,
        body: Body { text: text.into(), html: None },
        read,
        ..Default::default()
    };
    mb.add_message(m).unwrap()
}

fn test_session() -> Session {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    let acc1 = mb.accounts[0].id;
    let inbox1 = mb.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let sent1 = mb.folder_of_kind(acc1, FolderKind::Sent).unwrap();
    let archive1 = mb.folder_of_kind(acc1, FolderKind::Archive).unwrap();
    let deleted1 = mb.folder_of_kind(acc1, FolderKind::Deleted).unwrap();
    let junk1 = mb.folder_of_kind(acc1, FolderKind::Junk).unwrap();

    // Second account to test `allAccounts` toggle.
    let acc2 =
        mb.add_account(Account { name: "Work".into(), email: "avery@work.example".into(), display_name: "Avery Work".into(), ..Default::default() });
    let inbox2 = mb.folder_of_kind(acc2, FolderKind::Inbox).unwrap();

    // Peter has multiple unrelated subjects across Inbox, Sent, and Archive, plus Deleted/Junk noise.
    add_msg(
        &mut mb,
        inbox1,
        ("Peter B.", "Peter@Example.ORG"),
        &[("Avery", "avery@example.org")],
        "Data availability",
        ts(20, 8, 30),
        "Data is ready",
        false,
    );
    add_msg(
        &mut mb,
        sent1,
        ("Avery", "avery@example.org"),
        &[("Peter", "peter@example.org")],
        "Re: Data availability",
        ts(20, 8, 54),
        "Thanks!",
        true,
    );
    add_msg(
        &mut mb,
        archive1,
        ("Peter Berthelemy", "peter@example.org"),
        &[("Avery", "avery@example.org")],
        "MATLAB source code",
        ts(21, 9, 20),
        "Attached script",
        false,
    );
    // Deleted and Junk messages from Peter must NOT appear.
    add_msg(&mut mb, deleted1, ("Peter", "peter@example.org"), &[("Avery", "avery@example.org")], "Deleted note", ts(22, 10, 0), "ignore", false);
    add_msg(&mut mb, junk1, ("Peter", "peter@example.org"), &[("Avery", "avery@example.org")], "Junk note", ts(22, 10, 5), "ignore", false);

    // Peter's alternate email in account 1 + same person in account 2.
    add_msg(
        &mut mb,
        inbox1,
        ("Peter Alt", "peter.alt@example.org"),
        &[("Avery", "avery@example.org")],
        "Alt address mail",
        ts(22, 11, 0),
        "From alt",
        true,
    );
    add_msg(
        &mut mb,
        inbox2,
        ("Peter Work", "peter@example.org"),
        &[("Work", "avery@work.example")],
        "Second account mail",
        ts(23, 12, 0),
        "Cross account",
        false,
    );

    // Contact card linking Bob's two emails automatically.
    mb.add_contact(Contact {
        first: "Bob".into(),
        last: "Smith".into(),
        emails: vec![Labeled::new("work", "bob@example.org"), Labeled::new("home", "bob.home@example.org")],
        ..Default::default()
    });
    add_msg(&mut mb, inbox1, ("Bob", "bob@example.org"), &[("Avery", "avery@example.org")], "Topic A", ts(19, 14, 0), "hello", true);
    add_msg(&mut mb, inbox1, ("Bob Home", "bob.home@example.org"), &[("Avery", "avery@example.org")], "Topic B", ts(21, 15, 0), "hi again", false);

    Session::at(mb, ts(24, 9, 0), 0)
}

#[test]
fn collapsed_folder_groups_leave_chat_messages_selectable() {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let sender = ("Peter", "peter@example.org");
    let recipient = [("Avery", "avery@example.org")];
    let first = add_msg(&mut mb, inbox, sender, &recipient, "First", ts(24, 8, 0), "one", true);
    let last = add_msg(&mut mb, inbox, sender, &recipient, "Last", ts(24, 8, 30), "two", true);
    let mut s = Session::at(mb, ts(24, 9, 0), 0);

    run(&mut s, "view.collapseAllGroups", json!({}));
    assert_eq!(s.rows()[0].folded, Some(2));
    run(&mut s, "view.contactConversations", json!({"value": true}));
    for message in [first, last] {
        run(&mut s, "mail.selectCorrespondent", json!({"key": sender.1, "messageId": message}));
        assert_eq!(s.reading(), Some(message));
        assert_eq!(s.acting_on(), vec![message]);
        assert_eq!(s.selected_alone(), vec![message]);
    }
    for command in ["view.collapseGroup", "view.expandGroup", "view.collapseAllGroups", "view.expandAllGroups"] {
        assert!(!s.enabled(command), "{command}");
    }

    run(&mut s, "view.contactConversations", json!({"value": false}));
    assert_eq!(s.rows()[0].folded, Some(2));
}

#[test]
fn aggregates_by_folder_scope_and_respects_all_accounts_toggle() {
    let mut s = test_session();
    // In Inbox (default active folder): lists only correspondents with received mail in Inbox.
    let list = summaries(&s, false, Filter::All, "");
    let keys: Vec<&str> = list.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["peter.alt@example.org", "bob.home@example.org", "peter@example.org"]);

    let peter = list.iter().find(|c| c.key == "peter@example.org").unwrap();
    assert_eq!(peter.message_count, 1);
    assert_eq!(peter.unread_count, 1);
    assert_eq!(peter.latest_subject, "Data availability");
    assert_eq!(peter.name, "Peter B.");

    let bob = list.iter().find(|c| c.key == "bob.home@example.org").unwrap();
    assert_eq!(bob.name, "Bob Smith");
    assert_eq!(bob.message_count, 2);
    assert_eq!(bob.unread_count, 1);
    assert_eq!(bob.addresses, vec!["bob.home@example.org", "bob@example.org"]);

    // Cross-account Inbox mode includes account 2's Inbox message for Peter.
    let list_all = summaries(&s, true, Filter::All, "");
    let peter_all = list_all.iter().find(|c| c.key == "peter@example.org").unwrap();
    assert_eq!(peter_all.message_count, 2);
    assert_eq!(peter_all.unread_count, 2);
    assert_eq!(peter_all.latest_subject, "Second account mail");

    // In Sent folder: lists ONLY correspondents to whom we sent mail (excludes Bob and Peter Alt).
    let acc1 = s.mailbox.accounts[0].id;
    s.view.folder = s.mailbox.folder_of_kind(acc1, FolderKind::Sent).unwrap();
    let sent_list = summaries(&s, false, Filter::All, "");
    let sent_keys: Vec<&str> = sent_list.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(sent_keys, ["peter@example.org"]);
    assert_eq!(sent_list[0].latest_subject, "Re: Data availability");

    // Chat timeline (`messages_for`) still aggregates the full conversation across Inbox, Sent, and Archive.
    let (_, full_ids) = messages_for(&s, "peter@example.org", false, Filter::All, "");
    assert_eq!(full_ids.len(), 3);
}

#[test]
fn manual_merge_and_unmerge_are_non_destructive_and_undoable() {
    let mut s = test_session();
    let msg_count_before = s.mailbox.messages.len();

    let res = run(&mut s, "mail.mergeCorrespondents", json!({"addresses": ["peter@example.org", "peter.alt@example.org"], "name": "Prof. Peter"}));
    assert_eq!(res["groups"], 1);
    assert_eq!(s.mailbox.messages.len(), msg_count_before);

    let list = summaries(&s, false, Filter::All, "");
    let peter = list.iter().find(|c| c.key == "peter.alt@example.org").unwrap();
    assert_eq!(peter.name, "Prof. Peter");
    assert_eq!(peter.message_count, 2);
    assert_eq!(peter.addresses, vec!["peter.alt@example.org", "peter@example.org"]);
    assert!(peter.manually_merged);

    // Chronological order oldest -> newest.
    let (_, ids) = messages_for(&s, "peter@example.org", false, Filter::All, "");
    assert_eq!(ids.len(), 4);
    let subjects: Vec<&str> = ids.iter().map(|id| s.mailbox.message(*id).unwrap().subject.as_str()).collect();
    assert_eq!(subjects, ["Data availability", "Re: Data availability", "MATLAB source code", "Alt address mail"]);

    // Pagination window.
    let (page, older) = paginate_latest(&ids, 2, 0);
    assert_eq!(page, &ids[2..4]);
    assert_eq!(older, 2);

    // Undo restores the unmerged state.
    assert!(s.undo());
    let list_after_undo = summaries(&s, false, Filter::All, "");
    assert_eq!(list_after_undo.len(), 3);
    assert!(s.redo());
    let list_after_redo = summaries(&s, false, Filter::All, "");
    assert_eq!(list_after_redo.len(), 2);

    // Unmerge splits them back cleanly without touching messages.
    let un = run(&mut s, "mail.unmergeCorrespondent", json!({"address": "peter.alt@example.org"}));
    assert_eq!(un["changed"], true);
    assert_eq!(un["groups"], 0);
    assert_eq!(s.mailbox.messages.len(), msg_count_before);
}

#[test]
fn view_commands_and_in_conversation_search_work() {
    let mut s = test_session();
    // Turning on thread conversations, then switching to contact conversations turns thread view off.
    run(&mut s, "view.conversations", json!({"value": true}));
    assert!(s.view.conversations);

    let toggled = run(&mut s, "view.contactConversations", json!({"value": true, "allAccounts": true}));
    assert_eq!(toggled["value"], true);
    assert_eq!(toggled["allAccounts"], true);
    assert!(!s.view.conversations);
    assert!(s.view.contact_conversations);

    run(&mut s, "mail.selectCorrespondent", json!({"key": "peter@example.org"}));
    assert_eq!(s.view.selected_correspondent.as_deref(), Some("peter@example.org"));

    let res = run(&mut s, "mail.correspondentMessages", json!({"query": "MATLAB", "limit": 10}));
    assert_eq!(res["total"], 1);
    assert_eq!(res["messages"][0]["subject"], "MATLAB source code");

    // Switching back to thread conversations turns contact view off.
    run(&mut s, "view.conversations", json!({"value": true}));
    assert!(s.view.conversations);
    assert!(!s.view.contact_conversations);
}

#[test]
fn click_to_mark_read_option_b_and_message_id_work() {
    let mut s = test_session();
    // Add a draft to Peter so we verify drafts are never auto-marked read.
    let drafts1 = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Drafts).unwrap();
    let draft_id = s
        .mailbox
        .add_message(Message {
            folder: drafts1,
            from: Address::new("Avery", "avery@example.org"),
            to: vec![Address::new("Peter", "peter@example.org")],
            subject: "Draft to Peter".into(),
            date: ts(22, 12, 0),
            received: ts(22, 12, 0),
            body: Body { text: "WIP".into(), html: None },
            read: false,
            draft: true,
            ..Default::default()
        })
        .unwrap();

    // Auto-selecting on entering contact view does NOT mark anything read.
    run(&mut s, "view.contactConversations", json!({"value": true}));
    let (_, peter_ids) = messages_for(&s, "peter@example.org", false, Filter::All, "");
    let unread_before: Vec<Id> = peter_ids.iter().copied().filter(|id| !s.mailbox.message(*id).unwrap().read).collect();
    assert_eq!(unread_before.len(), 3); // Data availability, MATLAB source code, and the Draft.
    let rev_before = s.rev();

    // Clicking Peter's row (`mail.selectCorrespondent` without messageId) uses Option B:
    // only the latest unread non-draft message is marked read, without adding an undo step.
    run(&mut s, "mail.selectCorrespondent", json!({"key": "peter@example.org"}));
    assert!(!s.mailbox.message(peter_ids[0]).unwrap().read, "older unread message stays unread");
    assert!(s.mailbox.message(peter_ids[2]).unwrap().read, "latest unread non-draft is marked read");
    assert!(!s.mailbox.message(draft_id).unwrap().read, "drafts are never auto-marked read");
    assert!(!s.can_undo(), "click-to-mark-read does not pollute undo history");
    assert!(s.rev() > rev_before);

    // Clicking a specific older unread bubble marks that message read too.
    run(&mut s, "mail.selectCorrespondent", json!({"key": "peter@example.org", "messageId": peter_ids[0]}));
    assert!(s.mailbox.message(peter_ids[0]).unwrap().read);
    assert_eq!(s.sel.focus(), Some(peter_ids[0]));

    // With `mark_read_on_open = false` or `reading_pane = Pane::Off`, selection marks nothing read.
    run(&mut s, "mail.markUnread", json!({"ids": [peter_ids[0], peter_ids[2]]}));
    s.prefs.mark_read_on_open = false;
    run(&mut s, "mail.selectCorrespondent", json!({"key": "peter@example.org"}));
    assert!(!s.mailbox.message(peter_ids[2]).unwrap().read);

    s.prefs.mark_read_on_open = true;
    s.view.reading_pane = crate::session::Pane::Off;
    run(&mut s, "mail.selectCorrespondent", json!({"key": "peter@example.org", "messageId": peter_ids[0]}));
    assert!(!s.mailbox.message(peter_ids[0]).unwrap().read);
}

#[test]
fn selection_scope_identity_resolution_custom_folders_and_mailbox_replace() {
    let mut s = test_session();
    let acc1 = s.mailbox.accounts[0].id;
    let acc2 = s.mailbox.accounts[1].id;
    let custom1 = s.mailbox.add_folder(acc1, None, "Projects").unwrap();
    let custom2 = s.mailbox.add_folder(acc2, None, "Receipts").unwrap();
    add_msg(&mut s.mailbox, custom1, ("Alpha", "alpha@example.org"), &[("Avery", "avery@example.org")], "P1", ts(23, 1, 0), "p1", false);
    add_msg(&mut s.mailbox, custom2, ("Beta", "beta@example.org"), &[("Work", "avery@work.example")], "R1", ts(23, 2, 0), "r1", false);

    // 1) Custom folder with allAccounts=true only lists correspondents from the active Custom folder.
    s.view.folder = custom1;
    let custom_list = summaries(&s, true, Filter::All, "");
    assert_eq!(custom_list.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["alpha@example.org"]);

    // 2) Junk E-mail folder excludes Junk messages consistently across list and timeline.
    s.view.folder = s.mailbox.folder_of_kind(acc1, FolderKind::Junk).unwrap();
    assert!(summaries(&s, false, Filter::All, "").is_empty());

    // 3) Selecting correspondent in account 2 with explicit allAccounts:true remembers that scope
    // for implicit-key `mail.correspondentMessages`, while explicit `allAccounts:false` overrides it.
    s.view.folder = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let inbox2 = s.mailbox.folder_of_kind(acc2, FolderKind::Inbox).unwrap();
    add_msg(&mut s.mailbox, inbox2, ("Acc2Only", "acc2only@example.org"), &[("Work", "avery@work.example")], "Acc2 hello", ts(23, 3, 0), "hi", false);
    s.view.contact_all_accounts = false;
    run(&mut s, "mail.selectCorrespondent", json!({"key": "acc2only@example.org", "allAccounts": true}));
    let implicit = run(&mut s, "mail.correspondentMessages", json!({}));
    assert_eq!(implicit["total"], 1);
    let err = s.run("mail.correspondentMessages", &json!({"allAccounts": false})).unwrap_err();
    assert!(err.to_string().contains("no conversation"));

    // 4) Merging selected `z@example.org` with Contact-linked `bob@example.org` resolves
    // through IdentityMap to canonical key `bob.home@example.org` (`bob.home@example.org` < `bob@example.org` < `z@example.org`).
    let inbox1 = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    add_msg(&mut s.mailbox, inbox1, ("Zed", "z@example.org"), &[("Avery", "avery@example.org")], "Z mail", ts(23, 4, 0), "z", true);
    run(&mut s, "mail.selectCorrespondent", json!({"key": "z@example.org"}));
    run(&mut s, "mail.mergeCorrespondents", json!({"addresses": ["z@example.org", "bob@example.org"]}));
    assert_eq!(s.view.selected_correspondent.as_deref(), Some("bob.home@example.org"));

    // 5) `replace_mailbox` clears transient selected correspondent while preserving view mode.
    run(&mut s, "view.contactConversations", json!({"value": true, "allAccounts": true}));
    s.replace_mailbox(Mailbox::with_local_account("New", "new@example.org"), None);
    assert!(s.view.selected_correspondent.is_none());
    assert!(s.view.selected_correspondent_all_accounts.is_none());
    assert!(s.view.contact_conversations);
    assert!(s.view.contact_all_accounts);
}

#[test]
fn review_regressions_focus_unified_scope_and_dates() {
    let mut s = test_session();
    let acc1 = s.mailbox.accounts[0].id;
    let acc2 = s.mailbox.accounts[1].id;
    let inbox1 = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let archive1 = s.mailbox.folder_of_kind(acc1, FolderKind::Archive).unwrap();

    // M2: Selecting an Archive message in Inbox contact mode keeps `sel.focus()` across mark_opened/normalize.
    let arch_unread = add_msg(
        &mut s.mailbox,
        archive1,
        ("Archive Sender", "arch@example.org"),
        &[("Avery", "avery@example.org")],
        "Archived topic",
        ts(24, 8, 0),
        "archive body",
        false,
    );
    add_msg(
        &mut s.mailbox,
        inbox1,
        ("Archive Sender", "arch@example.org"),
        &[("Avery", "avery@example.org")],
        "Inbox topic",
        ts(23, 8, 0),
        "inbox body",
        true,
    );
    run(&mut s, "view.contactConversations", json!({"value": true}));
    let sel_res = run(&mut s, "mail.selectCorrespondent", json!({"key": "arch@example.org", "messageId": arch_unread}));
    assert_eq!(sel_res["focused"], arch_unread);
    assert_eq!(s.sel.focus(), Some(arch_unread), "Archive message must remain focused after normalize");
    run(&mut s, "mail.flag", json!({"flag": "flagged"}));
    assert_eq!(s.mailbox.message(arch_unread).unwrap().flag, mailcraft_model::FlagStatus::Flagged);

    // Turning off contact mode returns ordinary folder pruning (Inbox drops Archive focus).
    run(&mut s, "view.contactConversations", json!({"value": false}));
    assert_ne!(s.sel.focus(), Some(arch_unread));

    run(&mut s, "view.contactConversations", json!({"value": true}));
    run(&mut s, "mail.selectCorrespondent", json!({"key": "arch@example.org", "messageId": arch_unread}));
    run(&mut s, "mail.reply", json!({}));
    assert_eq!(s.compose.as_ref().unwrap().subject, "RE: Archived topic");
    s.compose = None;
    let timeline = s.correspondent_timeline("arch@example.org", false, Filter::All, "");
    assert!(std::sync::Arc::ptr_eq(&timeline, &s.correspondent_timeline("arch@example.org", false, Filter::All, "")));
    run(&mut s, "mail.delete", json!({}));
    assert_eq!(s.mailbox.message(arch_unread).unwrap().folder, s.mailbox.folder_of_kind(acc1, FolderKind::Deleted).unwrap());
    assert!(!s.correspondent_timeline("arch@example.org", false, Filter::All, "").1.contains(&arch_unread));
    run(&mut s, "view.contactConversations", json!({"value": false}));

    // M3: In Unified Inbox anchored to account 1, explicit `allAccounts: false` narrows scope to account 1.
    let inbox2 = s.mailbox.folder_of_kind(acc2, FolderKind::Inbox).unwrap();
    add_msg(&mut s.mailbox, inbox2, ("Ada", "ada@example.org"), &[("Work", "avery@work.example")], "Only Acc2", ts(24, 8, 30), "hello", false);
    run(&mut s, "view.allAccounts", json!({"kind": "inbox"}));
    let default_list = run(&mut s, "mail.contactConversations", json!({}));
    assert!(default_list["conversations"].as_array().unwrap().iter().any(|c| c["key"] == "ada@example.org"));
    let narrowed = run(&mut s, "mail.contactConversations", json!({"allAccounts": false}));
    assert!(!narrowed["conversations"].as_array().unwrap().iter().any(|c| c["key"] == "ada@example.org"));
    let err = s.run("mail.correspondentMessages", &json!({"key": "ada@example.org", "allAccounts": false})).unwrap_err();
    assert!(err.to_string().contains("no conversation"));
    run(&mut s, "folder.select", json!({"id": inbox1}));

    // m2: Relative dates (`received:today`) bind to session clock/week_start in both summaries and messages_for.
    add_msg(
        &mut s.mailbox,
        inbox1,
        ("Today Person", "today@example.org"),
        &[("Avery", "avery@example.org")],
        "Fresh Today",
        ts(24, 8, 45),
        "today note",
        false,
    );
    let today_sum = summaries(&s, false, Filter::All, "received:today");
    assert!(today_sum.iter().any(|c| c.key == "today@example.org"));
    let (_, today_ids) = messages_for(&s, "today@example.org", false, Filter::All, "received:today");
    assert_eq!(today_ids.len(), 1);
    let key = "today@example.org";
    let has_row = |s: &Session| s.correspondent_rows(false, Filter::All, "received:today").iter().any(|row| row.key == key);
    assert!(has_row(&s));
    assert_eq!(s.correspondent_timeline(key, false, Filter::All, "received:today").1, today_ids);
    s.clock.now = Some(ts(25, 9, 0));
    assert!(!has_row(&s));
    assert!(s.correspondent_timeline(key, false, Filter::All, "received:today").1.is_empty());
}

#[test]
fn timeline_matches_unicode_sender_and_blind_copied_alias() {
    let mut s = test_session();
    let inbox = s.view.folder;
    let incoming = add_msg(&mut s.mailbox, inbox, ("Kelvin", "K@intranet"), &[], "Unicode sender", ts(20, 0, 0), "", true);
    let outgoing = add_msg(&mut s.mailbox, inbox, ("Avery", "avery@example.org"), &[], "Blind copy", ts(21, 0, 0), "", true);
    s.mailbox.message_mut(outgoing).unwrap().bcc.push(Address::new("Kelvin", "ALIAS@intranet"));
    assert_eq!(messages_for(&s, "k@intranet", false, Filter::All, "").1, vec![incoming]);
    s.mailbox.merge_correspondents(&["k@intranet".into(), "alias@intranet".into()], None).unwrap();
    assert_eq!(messages_for(&s, "k@intranet", false, Filter::All, "").1, vec![incoming, outgoing]);
}

#[test]
fn review_search_scopes_identity_and_selection_agree() {
    let mut s = test_session();
    let acc1 = s.mailbox.accounts[0].id;
    let acc2 = s.mailbox.accounts[1].id;
    let inbox1 = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let sent1 = s.mailbox.folder_of_kind(acc1, FolderKind::Sent).unwrap();
    let outbox1 = s.mailbox.folder_of_kind(acc1, FolderKind::Outbox).unwrap();
    let inbox2 = s.mailbox.folder_of_kind(acc2, FolderKind::Inbox).unwrap();
    let owner = ("Avery", "avery@example.org");

    // A keyword alone decides: a subject spelling `received:today` must not smuggle another day's
    // message into `received:today` through the substring fallback.
    add_msg(&mut s.mailbox, inbox1, ("Keyword", "keyword@example.org"), &[owner], "received:today", ts(23, 9, 0), "not today", false);
    s.view.folder = inbox1;
    s.view.scope = crate::Scope::Folder;
    s.view.search.clear();
    let keywords = summaries(&s, false, Filter::All, "received:today");
    assert!(!keywords.iter().any(|c| c.key == "keyword@example.org"));

    // The normal outgoing list contains the queued message, while searches of Sent Items exclude it.
    let queued = ("Outbox Only", "outbox@example.org");
    add_msg(&mut s.mailbox, outbox1, owner, &[queued], "Outbox only note", ts(23, 10, 0), "queued", false);
    s.view.folder = sent1;
    assert!(summaries(&s, false, Filter::All, "").iter().any(|row| row.key == queued.1));
    s.view.folder = outbox1;
    assert!(summaries(&s, false, Filter::All, "Outbox only").iter().any(|row| row.key == queued.1));
    s.view.folder = sent1;
    assert!(summaries(&s, false, Filter::All, "Outbox only").is_empty());
    s.view.scope = crate::Scope::Subfolders;
    assert!(summaries(&s, false, Filter::All, "Outbox only").is_empty());

    // A mailbox search looks in the folders of the account in view, not every account, even with
    // All Accounts on and no Unified folder in view.
    add_msg(
        &mut s.mailbox,
        inbox2,
        ("Acc2 Only", "acc2only@example.org"),
        &[("Work", "avery@work.example")],
        "Second account note",
        ts(23, 11, 0),
        "elsewhere",
        false,
    );
    s.view.folder = inbox1;
    s.view.contact_all_accounts = true;
    s.view.scope = crate::Scope::Mailbox;
    assert!(summaries(&s, true, Filter::All, "Second account note").is_empty());

    // Everywhere still searches every mailbox.
    s.view.scope = crate::Scope::Everywhere;
    assert!(summaries(&s, true, Filter::All, "Second account note").iter().any(|c| c.key == "acc2only@example.org"));

    // A unified inbox is anchored to one account unless All Accounts says otherwise: an explicit
    // `allAccounts: false` narrows a folder, subfolders, or mailbox search of it to that account,
    // the same way it narrows the list without a search.
    run(&mut s, "view.allAccounts", json!({"kind": "inbox"}));
    assert!(s.view.unified.is_some());
    for scope in ["folder", "subfolders", "mailbox"] {
        run(&mut s, "view.search", json!({"query": "Second account note", "scope": scope}));
        let narrowed = run(&mut s, "mail.contactConversations", json!({"allAccounts": false}));
        assert!(
            !narrowed["conversations"].as_array().unwrap().iter().any(|c| c["key"] == "acc2only@example.org"),
            "allAccounts: false must not list the other account's conversation with scope {scope}"
        );
    }
    s.view.scope = crate::Scope::Folder;
    s.view.search = "Second account note".into();
    let everywhere = run(&mut s, "mail.contactConversations", json!({"allAccounts": true}));
    assert!(everywhere["conversations"].as_array().unwrap().iter().any(|c| c["key"] == "acc2only@example.org"));
    run(&mut s, "folder.select", json!({"id": inbox1}));
    s.view.scope = crate::Scope::Folder;
    s.view.search.clear();

    // A contact card naming the owner first is not this conversation's primary address.
    s.mailbox.add_contact(Contact {
        first: "Team".into(),
        emails: vec![Labeled::new("me", "avery@example.org"), Labeled::new("work", "team@example.org")],
        ..Default::default()
    });
    add_msg(&mut s.mailbox, inbox1, ("Team", "team@example.org"), &[owner], "Team note", ts(23, 13, 0), "hi", true);
    let team_id = add_msg(&mut s.mailbox, inbox1, ("Team", "team@example.org"), &[owner], "Team follow-up", ts(23, 13, 30), "hi again", true);
    let team = summaries(&s, false, Filter::All, "").into_iter().find(|c| c.key == "team@example.org").expect("team conversation");
    assert_eq!(team.primary_email, "team@example.org");

    // Turning the contact view on aligns the selection with the conversation it shows.
    add_msg(&mut s.mailbox, inbox2, ("Else", "else@example.org"), &[("Work", "avery@work.example")], "Else note", ts(23, 14, 0), "x", true);
    s.sel.messages = vec![team_id];
    s.view.selected_correspondent = Some("nobody@example.org".into());
    s.view.contact_conversations = false;
    run(&mut s, "view.contactConversations", json!({"value": true, "allAccounts": true}));
    let selected = s.view.selected_correspondent.clone().expect("a conversation is selected");
    let (_, ids) = messages_for(&s, &selected, true, Filter::All, "");
    assert!(s.sel.focus().is_some_and(|id| ids.contains(&id)), "focus follows the conversation on show");

    // A multi-selection spanning two conversations loses the messages of the one left behind:
    // commands without explicit ids would otherwise act on a message the pane no longer shows.
    let peter_id = *messages_for(&s, "peter@example.org", false, Filter::All, "").1.last().expect("Peter's mail");
    let bob_id = *messages_for(&s, "bob.home@example.org", false, Filter::All, "").1.last().expect("Bob's mail");
    s.view.selected_correspondent = Some("peter@example.org".into());
    s.sel.messages = vec![bob_id, peter_id];
    run(&mut s, "view.contactConversations", json!({"value": true}));
    assert_eq!(s.sel.messages, vec![peter_id], "only the shown conversation's messages stay selected");

    // A keyword is not answered by a contact's display name: a read conversation whose name spells
    // `is:unread` is not unread mail.
    add_msg(&mut s.mailbox, inbox1, ("is:unread", "literal@example.org"), &[owner], "Read note", ts(23, 12, 30), "read", true);
    assert!(!summaries(&s, false, Filter::All, "is:unread").iter().any(|c| c.key == "literal@example.org"));

    // A search of Deleted/Junk never lists a conversation the reading pane refuses to open.
    let deleted1 = s.mailbox.folder_of_kind(acc1, FolderKind::Deleted).unwrap();
    add_msg(&mut s.mailbox, deleted1, ("Trash Only", "trash@example.org"), &[owner], "Trash only note", ts(23, 12, 45), "junk", false);
    s.view.folder = deleted1;
    assert!(summaries(&s, false, Filter::All, "Trash only note").is_empty());
    assert!(messages_for(&s, "trash@example.org", false, Filter::All, "Trash only note").1.is_empty());
    s.view.folder = inbox1;

    // Opening a conversation that shows no message under the current search must not mark a
    // hidden message read.
    s.prefs.mark_read_on_open = true;
    let silent = add_msg(&mut s.mailbox, inbox1, ("Silent", "silent@example.org"), &[owner], "Silent note", ts(23, 12, 50), "shh", false);
    s.mailbox_changed();
    run(&mut s, "mail.selectCorrespondent", json!({"key": "silent@example.org", "markRead": false}));
    assert!(!s.mailbox.message(silent).expect("silent message").read);

    // Entering the contact view with nothing selected opens the newest message of the conversation
    // it shows; an empty selection only means "cleared" once the pane is already open.
    s.view.contact_conversations = false;
    s.view.selected_correspondent = Some("silent@example.org".into());
    s.sel.clear_messages();
    run(&mut s, "view.contactConversations", json!({"value": true}));
    let (_, shown) = messages_for(&s, "silent@example.org", s.view.selected_correspondent_all_accounts.unwrap_or(false), Filter::All, "");
    let latest = *shown.last().expect("Silent's conversation has a message");
    assert_eq!(s.sel.messages, vec![latest], "entering the contact view selects the newest message");
}

#[test]
fn narrowing_the_accounts_keeps_only_the_selection_that_was_clicked() {
    let mut s = test_session();
    let acc1 = s.mailbox.accounts[0].id;
    let acc2 = s.mailbox.accounts[1].id;
    let inbox1 = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let inbox2 = s.mailbox.folder_of_kind(acc2, FolderKind::Inbox).unwrap();
    let owner = ("Avery", "avery@example.org");
    let first = add_msg(&mut s.mailbox, inbox1, ("Maya", "maya@example.org"), &[owner], "Maya first", ts(24, 9, 0), "a", false);
    let second = add_msg(&mut s.mailbox, inbox2, ("Maya", "maya@example.org"), &[owner], "Maya second", ts(24, 10, 0), "b", true);

    // All Accounts is on and the second account's message is the one clicked. Closing All Accounts
    // leaves the same conversation (it has mail in the first account too), but the clicked message
    // is no longer shown: it must not be replaced by another message the owner never chose.
    s.view.folder = inbox1;
    s.view.contact_conversations = true;
    s.view.contact_all_accounts = true;
    s.view.selected_correspondent = Some("maya@example.org".into());
    s.view.selected_correspondent_all_accounts = Some(true);
    s.sel.messages = vec![second];
    run(&mut s, "view.contactConversations", json!({"allAccounts": false}));
    assert_eq!(s.view.selected_correspondent.as_deref(), Some("maya@example.org"));
    assert!(s.sel.messages.is_empty(), "hiding the clicked message clears instead of choosing another");
    let _ = s.run("mail.markRead", &json!({}));
    assert!(!s.mailbox.message(first).expect("first message").read, "mail no click selected stays unread");
}

#[test]
fn switching_correspondents_keeps_reply_and_delete_on_the_new_one() {
    let mut s = test_session();
    let acc1 = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(acc1, FolderKind::Inbox).unwrap();
    let archive = s.mailbox.folder_of_kind(acc1, FolderKind::Archive).unwrap();
    let owner = ("Avery", "avery@example.org");
    let first = add_msg(&mut s.mailbox, inbox, ("First Person", "first@example.org"), &[owner], "First topic", ts(24, 8, 0), "one", true);
    let second = add_msg(&mut s.mailbox, archive, ("Second Person", "second@example.org"), &[owner], "Second topic", ts(24, 9, 0), "two", true);

    run(&mut s, "view.contactConversations", json!({"value": true}));
    run(&mut s, "mail.selectCorrespondent", json!({"key": "first@example.org", "messageId": first}));
    assert_eq!(s.sel.messages, vec![first]);
    run(&mut s, "mail.selectCorrespondent", json!({"key": "second@example.org", "messageId": second}));
    assert_eq!(s.sel.messages, vec![second], "the new correspondent replaces the old selection");

    run(&mut s, "mail.reply", json!({}));
    let compose = s.compose.as_ref().expect("reply is open");
    assert_eq!(compose.subject, "RE: Second topic", "Reply must answer the correspondent just selected");
    assert!(compose.to.contains("second@example.org"), "Reply is addressed to the new correspondent: {}", compose.to);
    s.compose = None;

    run(&mut s, "mail.delete", json!({}));
    let deleted = s.mailbox.folder_of_kind(acc1, FolderKind::Deleted).unwrap();
    assert_eq!(s.mailbox.message(second).unwrap().folder, deleted, "Delete acts on the new selection");
    assert_eq!(s.mailbox.message(first).unwrap().folder, inbox, "the previous correspondent's mail is untouched");
}

#[test]
fn a_merge_union_over_the_limit_is_refused_in_the_window_language() {
    let mut s = test_session();
    let one: Vec<String> = (0..50).map(|i| format!("a{i}@one.example")).collect();
    let two: Vec<String> = (0..50).map(|i| format!("b{i}@two.example")).collect();
    s.mailbox.correspondent_aliases.push(CorrespondentGroup { name: "One".into(), addresses: one.clone() });
    s.mailbox.correspondent_aliases.push(CorrespondentGroup { name: "Two".into(), addresses: two.clone() });

    let error = s
        .run("mail.mergeCorrespondents", &json!({"addresses": ["a0@one.example", "b0@two.example"]}))
        .expect_err("merging the two groups would hold 100 addresses");
    assert!(matches!(error, CmdError::Said(_)), "a value in the refusal is looked up as a template: {error:?}");
    assert_eq!(error.to_string(), "at most 50 addresses may be merged together");
    // A refused merge changes nothing: both groups keep their name and every address.
    assert_eq!(s.mailbox.correspondent_aliases.len(), 2, "a refused merge changes nothing");
    assert_eq!(s.mailbox.correspondent_aliases[0].name, "One", "the first group keeps its name");
    assert_eq!(s.mailbox.correspondent_aliases[0].addresses, one, "the first group keeps all its addresses");
    assert_eq!(s.mailbox.correspondent_aliases[1].name, "Two", "the second group keeps its name");
    assert_eq!(s.mailbox.correspondent_aliases[1].addresses, two, "the second group keeps all its addresses");

    // Exactly 50 addresses (all addresses of one existing group) is accepted and merges to one
    // group holding all 50.
    let mut s = test_session();
    let fifty: Vec<String> = (0..50).map(|i| format!("a{i}@one.example")).collect();
    s.mailbox.correspondent_aliases.push(CorrespondentGroup { name: "One".into(), addresses: fifty.clone() });
    let merged = run(&mut s, "mail.mergeCorrespondents", json!({"addresses": fifty}));
    assert_eq!(merged["groups"], json!(1), "the merged group is the only one left");
    let group = &merged["group"];
    assert_eq!(group["addresses"].as_array().expect("addresses").len(), 50, "exactly 50 addresses merge");
    assert_eq!(group["name"], json!("One"), "the merged group inherits the existing name");
    assert_eq!(s.mailbox.correspondent_aliases.len(), 1, "one group remains");
    assert_eq!(s.mailbox.correspondent_aliases[0].addresses.len(), 50, "the one group holds all 50 addresses");

    let fr = test_support::po(&[("at most {max} addresses may be merged together", "au plus {max} adresses peuvent être fusionnées")]);
    test_support::with_catalogue(Lang::French, &fr, || {
        assert_eq!(error.in_lang(Lang::French), "au plus 50 adresses peuvent être fusionnées");
    });
}

#[test]
fn a_plain_address_list_over_the_limit_is_refused_with_the_plain_error() {
    let mut s = test_session();
    // 51 plain addresses (no existing group involved) must still hit the plain count error, not a
    // localized/template one, and change nothing.
    let addresses: Vec<String> = (0..51).map(|i| format!("c{i}@three.example")).collect();
    let error = s.run("mail.mergeCorrespondents", &json!({"addresses": addresses})).expect_err("51 addresses is over the limit");
    assert!(matches!(error, CmdError::Params(_)), "a plain count error is a parameter error: {error:?}");
    assert!(error.to_string().contains("expected 2 to 50 addresses"), "plain over-long input keeps the plain error: {error}");
    assert!(s.mailbox.correspondent_aliases.is_empty(), "a refused merge creates no group");

    // A single address is below the minimum and gets the same plain error.
    let error = s.run("mail.mergeCorrespondents", &json!({"addresses": ["c0@three.example"]})).expect_err("one address is under the minimum");
    assert!(matches!(error, CmdError::Params(_)), "a plain count error is a parameter error: {error:?}");
    assert!(error.to_string().contains("expected 2 to 50 addresses"), "one address keeps the plain error: {error}");
    assert!(s.mailbox.correspondent_aliases.is_empty(), "a refused merge creates no group");
}

#[test]
fn cached_correspondent_rows_follow_search_accounts_folder_and_sort() {
    let mut s = test_session();
    let inbox = s.view.folder;
    let sent = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Sent).unwrap();
    let work = s.mailbox.folder_of_kind(s.mailbox.accounts[1].id, FolderKind::Inbox).unwrap();
    let owner = ("Avery", "avery@example.org");
    let first = ("First", "first@example.org");
    let second = ("Second", "second@example.org");
    let archived = ("Archived", "archive-probe@example.org");
    let nested = ("Nested", "nested-probe@example.org");
    let acc = s.mailbox.accounts[0].id;
    let child = s.mailbox.add_folder(acc, Some(inbox), "Nested inbox").unwrap();
    add_msg(&mut s.mailbox, child, nested, &[owner], "Cache probe", ts(17, 8, 0), "", true);
    let archive = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Archive).unwrap();
    add_msg(&mut s.mailbox, archive, archived, &[owner], "Cache probe", ts(22, 8, 0), "", true);
    let early = add_msg(&mut s.mailbox, inbox, first, &[owner], "Cache probe", ts(18, 8, 0), "", true);
    let reply = add_msg(&mut s.mailbox, sent, owner, &[first], "Cache probe", ts(19, 8, 0), "", true);
    add_msg(&mut s.mailbox, inbox, second, &[owner], "Cache probe", ts(20, 8, 0), "", true);
    add_msg(&mut s.mailbox, work, ("Work", "work@example.org"), &[owner], "Cache probe", ts(21, 8, 0), "", true);
    let keys = |s: &Session, all| s.correspondent_rows(all, Filter::All, &s.view.search).iter().map(|r| r.key.clone()).collect::<Vec<_>>();
    assert!(!keys(&s, false).iter().any(|key| key == "work@example.org"));
    assert!(keys(&s, true).iter().any(|key| key == "work@example.org"));
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"folder"}));
    assert_eq!(keys(&s, true), [second.1, first.1]);
    assert_eq!(keys(&s, false), [second.1, first.1]);
    let warm = s.correspondent_rows(false, Filter::All, &s.view.search);
    assert!(std::sync::Arc::ptr_eq(&warm, &s.correspondent_rows(false, Filter::All, &s.view.search)));
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"subfolders"}));
    assert_eq!(keys(&s, false), [second.1, first.1, nested.1]);
    assert_eq!(keys(&s, true), [second.1, first.1, nested.1]);
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"mailbox"}));
    assert_eq!(keys(&s, false), [archived.1, second.1, first.1, nested.1]);
    assert_eq!(keys(&s, true), [archived.1, second.1, first.1, nested.1]);
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"everywhere"}));
    let all = crate::correspondents::default_all_accounts(&s);
    assert!(all);
    assert_eq!(keys(&s, all), [archived.1, "work@example.org", second.1, first.1, nested.1]);
    let everywhere = run(&mut s, "mail.contactConversations", json!({"allAccounts":false}));
    assert_eq!(everywhere["allAccounts"], true);
    assert!(everywhere["conversations"].as_array().unwrap().iter().any(|row| row["key"] == "work@example.org"));
    assert_eq!(s.correspondent_timeline(first.1, false, Filter::All, "").1, [early, reply]);
    run(&mut s, "view.reverseSort", json!({}));
    assert_eq!(keys(&s, all), [nested.1, first.1, second.1, "work@example.org", archived.1]);
    assert_eq!(s.correspondent_timeline(first.1, false, Filter::All, "").1, [early, reply]);
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"folder"}));
    assert_eq!(keys(&s, false), [first.1, second.1]);
    run(&mut s, "folder.select", json!({"id":sent}));
    run(&mut s, "view.search", json!({"query":"Cache probe", "scope":"folder"}));
    assert_eq!(keys(&s, false), [first.1]);
    run(&mut s, "view.search", json!({"query":"unrelated text", "scope":"everywhere"}));
    let explicit = run(&mut s, "mail.contactConversations", json!({"query":"Cache probe"}));
    assert!(explicit["conversations"].as_array().unwrap().iter().any(|row| row["key"] == "work@example.org"));
}

#[test]
fn warm_timeline_keeps_sent_selection_until_deleted() {
    let mut s = test_session();
    let inbox = s.view.folder;
    let sent = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, FolderKind::Sent).unwrap();
    let key = "peter@example.org";
    s.prefs.mark_read_on_open = false;
    s.view.contact_conversations = true;
    s.view.selected_correspondent = Some(key.into());
    s.view.selected_correspondent_all_accounts = Some(false);
    let warm = s.correspondent_timeline(key, false, Filter::All, "");
    let incoming = warm.1.iter().copied().find(|id| s.mailbox.message(*id).unwrap().folder == inbox).unwrap();
    let builds = TIMELINE_BUILDS.get();
    run(&mut s, "mail.select", json!({"id":incoming}));
    assert_eq!(s.sel.messages, [incoming]);
    assert_eq!(TIMELINE_BUILDS.get(), builds, "selecting a message should reuse the warm timeline");
    let reply = warm.1.iter().copied().find(|id| s.mailbox.message(*id).unwrap().folder == sent).unwrap();
    run(&mut s, "mail.selectCorrespondent", json!({"key":key, "messageId":reply, "markRead":false}));
    assert_eq!(s.sel.messages, [reply]);
    assert_eq!(s.view.folder, inbox);
    run(&mut s, "mail.delete", json!({}));
    assert!(!s.sel.messages.contains(&reply));
    assert!(!s.correspondent_timeline(key, false, Filter::All, "").1.contains(&reply));
    assert!(s.correspondent_timeline(key, false, Filter::All, "").1.iter().any(|id| warm.1.contains(id)));
}

#[test]
fn ordinary_contact_selection_follows_everywhere_and_clear_search() {
    let mut s = test_session();
    let key = "peter@example.org";
    let work = s.mailbox.folder_of_kind(s.mailbox.accounts[1].id, FolderKind::Inbox).unwrap();
    let other = s.mailbox.messages.values().find(|m| m.folder == work && m.from.email == key).unwrap().id;
    let includes_other =
        |s: &mut Session| run(s, "mail.correspondentMessages", json!({}))["messages"].as_array().unwrap().iter().any(|m| m["id"] == other);
    run(&mut s, "view.contactConversations", json!({"value":true}));
    run(&mut s, "mail.selectCorrespondent", json!({"key":key,"markRead":false}));
    assert!(!includes_other(&mut s));
    run(&mut s, "view.search", json!({"query":"Peter","scope":"everywhere"}));
    assert!(includes_other(&mut s));
    run(&mut s, "mail.selectCorrespondent", json!({"key":key,"messageId":other,"markRead":false}));
    run(&mut s, "view.clearSearch", json!({}));
    assert!(!includes_other(&mut s));
    assert!(!s.sel.messages.contains(&other));
}

#[test]
fn undoing_alias_changes_follows_the_focused_message() {
    let mut s = test_session();
    let key = "peter@example.org";
    let alias = "a-no-mail@example.org";
    run(&mut s, "view.contactConversations", json!({"value":true}));
    run(&mut s, "mail.selectCorrespondent", json!({"key":key,"markRead":false}));
    let focus = s.sel.focus().unwrap();
    run(&mut s, "mail.mergeCorrespondents", json!({"addresses":[alias,key]}));
    assert_eq!(s.view.selected_correspondent.as_deref(), Some(alias));
    assert!(s.undo());
    assert_eq!(s.view.selected_correspondent.as_deref(), Some(key));
    assert_eq!(s.sel.focus(), Some(focus));
    assert!(run(&mut s, "mail.correspondentMessages", json!({}))["messages"].as_array().unwrap().iter().any(|m| m["id"] == focus));
    assert!(s.redo());
    assert_eq!(s.view.selected_correspondent.as_deref(), Some(alias));
    assert_eq!(s.sel.focus(), Some(focus));
}
