// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rules that couldn't tell of new mail its server listed before it was fetched (#566): they
//! wait with it ([`Message::rules_waiting`]) and have their say once it is here whole.

use crate::*;

fn words(w: &str) -> Vec<String> {
    vec![w.to_string()]
}

/// A mailbox with an account, its Inbox and a folder "Kept"; the rules `rules` (ids from 1).
fn mailbox(rules: Vec<Rule>) -> (Mailbox, Id, Id) {
    let mut mb = Mailbox::with_local_account("Ada", "ada@example.org");
    let account = mb.accounts[0].id;
    let inbox = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let kept = mb.add_folder(account, None, "Kept").unwrap();
    for (n, mut rule) in rules.into_iter().enumerate() {
        (rule.id, rule.enabled) = (n as Id + 1, true);
        mb.rules.push(rule);
    }
    (mb, inbox, kept)
}

/// A message as a server lists it: its headers and a preview.
fn listed(mb: &mut Mailbox, inbox: Id) -> Id {
    let m = Message {
        folder: inbox,
        from: Address::new("Zoe", "zoe@example.org"),
        subject: "Report".into(),
        body: Body { text: "About the report".into(), html: None },
        unfetched: true,
        ..Default::default()
    };
    mb.add_message(m).unwrap()
}

/// The fetch: the text, the header's lines as they came, and it is whole.
fn fetched(mb: &mut Mailbox, id: Id, text: &str) {
    let m = mb.message_mut(id).unwrap();
    m.body.text = text.into();
    m.read_header = "From: Zoe <zoe@example.org>\nSubject: Report\n".into();
    m.unfetched = false;
}

fn clock() -> RuleClock {
    RuleClock { now: 1_800_000_000, zone: crate::time::Zone::UTC, due_hour: 17 }
}

#[test]
fn a_rule_that_couldnt_tell_acts_once_the_message_is_whole_and_one_that_acted_isnt_run_again() {
    let unless = Rule {
        conditions: vec![Condition::FromContains(words("zoe"))],
        exceptions: vec![Condition::BodyContains(words("unsubscribe"))],
        actions: vec![Action::Flag],
        ..Default::default()
    };
    let copy =
        |kept| Rule { conditions: vec![Condition::SubjectContains(words("report"))], actions: vec![Action::CopyTo(kept)], ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![]);
    for (n, mut rule) in [unless, copy(kept)].into_iter().enumerate() {
        (rule.id, rule.enabled) = (n as Id + 1, true);
        mb.rules.push(rule);
    }
    let m = listed(&mut mb, inbox);
    assert_eq!(mb.apply_rules(m, &clock()), ["".to_string()], "the copy, which could tell");
    assert_eq!(mb.messages_in(kept).count(), 1);
    let waiting = mb.message(m).unwrap().rules_waiting.clone().unwrap();
    let marked = Some(crate::Marks::of(mb.message(m).unwrap()));
    assert_eq!(
        *waiting,
        RulesWaiting {
            folder: inbox,
            rules: vec![RuleWaiting { rule: 1, ..Default::default() }],
            marked,
            categorized: vec![],
            binned: false,
            deferred: false,
            found: false,
            asked: false
        }
    );
    // A copy of it doesn't wait for anything.
    let other = mb.add_folder(mb.accounts[0].id, None, "Other").unwrap();
    let copied = mb.copy_message(m, other).unwrap();
    assert!(mb.message(copied).unwrap().rules_waiting.is_none());
    // Kept with the message in the file, and a file without it (or with nonsense there) has none.
    let json = serde_json::to_string(mb.message(m).unwrap()).unwrap();
    assert!(json.contains(r#""rulesWaiting":{"folder":"#), "{json}");
    assert_eq!(serde_json::from_str::<Message>(&json).unwrap().rules_waiting, Some(waiting));
    assert!(serde_json::from_str::<Message>(r#"{"id": 3, "rulesWaiting": "soon"}"#).unwrap().rules_waiting.is_none());
    // Its marks as they were, never a checksum; nonsense there is none, and the waiting rules stay.
    assert!(json.contains(r#""marked":{"#), "{json}");
    let odd = r#"{"id": 3, "rulesWaiting": {"folder": 2, "rules": [{"rule": 1}], "marks": 12345, "marked": "red"}}"#;
    let read = serde_json::from_str::<Message>(odd).unwrap().rules_waiting.unwrap();
    assert_eq!((read.folder, read.rules.len(), read.marked), (2, 1, None));
    // Not while it is only listed.
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    assert!(mb.message(m).unwrap().rules_waiting.is_some());
    fetched(&mut mb, m, "The report, in full.");
    assert_eq!(mb.run_waiting_rules(m, &clock()).len(), 1);
    let got = mb.message(m).unwrap();
    assert!(got.flag == FlagStatus::Flagged && got.rules_waiting.is_none());
    assert_eq!(mb.messages_in(kept).count(), 1, "the copy isn't made twice");
    // Once is all: back to its preview and fetched again, nothing runs.
    mb.message_mut(m).unwrap().flag = FlagStatus::None;
    mb.message_mut(m).unwrap().unfetched = true;
    fetched(&mut mb, m, "The report, in full.");
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    assert_eq!(mb.message(m).unwrap().flag, FlagStatus::None);
}

#[test]
fn an_exception_that_holds_once_the_text_is_here_leaves_the_message_alone() {
    let unless = Rule {
        conditions: vec![Condition::FromContains(words("zoe"))],
        exceptions: vec![Condition::BodyContains(words("unsubscribe"))],
        actions: vec![Action::Flag],
        ..Default::default()
    };
    let (mut mb, inbox, _) = mailbox(vec![unless]);
    let m = listed(&mut mb, inbox);
    mb.apply_rules(m, &clock());
    fetched(&mut mb, m, "To unsubscribe, write back.");
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    let got = mb.message(m).unwrap();
    assert!(got.flag == FlagStatus::None && got.rules_waiting.is_none());
}

/// A delete that an earlier build kept waiting on its own doesn't go once the message is here: its
/// rule acted as the message arrived, and isn't run again.
#[test]
fn a_delete_kept_waiting_on_its_own_by_an_earlier_build_doesnt_go() {
    let (mut mb, inbox, kept) = mailbox(vec![]);
    let mut rule = Rule {
        conditions: vec![Condition::SubjectContains(words("report"))],
        actions: vec![Action::CopyTo(kept), Action::Delete],
        ..Default::default()
    };
    (rule.id, rule.enabled) = (1, true);
    mb.rules.push(rule);
    let m = listed(&mut mb, inbox);
    let waiting = r#"{"folder": FOLDER, "rules": [{"rule": 1, "deleteOnly": true}]}"#.replace("FOLDER", &inbox.to_string());
    mb.message_mut(m).unwrap().rules_waiting = Some(Box::new(serde_json::from_str(&waiting).unwrap()));
    fetched(&mut mb, m, "The report.");
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    let got = mb.message(m).unwrap();
    assert!(got.folder == inbox && got.rules_waiting.is_none());
}

#[test]
fn the_waiting_rules_let_alone_a_message_moved_before_it_was_fetched() {
    let rule = Rule { conditions: vec![Condition::BodyContains(words("invoice"))], actions: vec![Action::Delete], ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![rule]);
    let m = listed(&mut mb, inbox);
    mb.apply_rules(m, &clock());
    assert!(mb.message(m).unwrap().rules_waiting.is_some());
    // The owner filed it meanwhile.
    mb.move_message(m, kept).unwrap();
    fetched(&mut mb, m, "The invoice, in full.");
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    let got = mb.message(m).unwrap();
    assert!(got.folder == kept && got.rules_waiting.is_none());
}

#[test]
fn nothing_waits_for_a_message_that_is_here_whole_or_found_or_run_by_hand() {
    let rule = Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![Action::Flag], ..Default::default() };
    let (mut mb, inbox, _) = mailbox(vec![rule]);
    // Here whole, the rule tells at once.
    let whole = listed(&mut mb, inbox);
    fetched(&mut mb, whole, "No.");
    mb.apply_rules(whole, &clock());
    assert!(mb.message(whole).unwrap().rules_waiting.is_none());
    // Mail its server had before, and Run Rules Now: not new mail.
    let found = listed(&mut mb, inbox);
    mb.apply_rules_found(found, &clock());
    mb.run_rules(found, true, &clock());
    assert!(mb.message(found).unwrap().rules_waiting.is_none());
}

#[test]
fn a_rule_that_shows_a_desktop_alert_marks_the_message_for_it_once_it_acts_after_the_fetch() {
    let alert = Rule { conditions: vec![Condition::BodyContains(words("invoice"))], alert: true, ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![alert]);
    let arrived = |mb: &mut Mailbox, text: &str, moved: Option<Id>| {
        let m = listed(mb, inbox);
        mb.apply_rules(m, &clock());
        // As it arrives, the rule can't tell: no alert yet.
        assert!(!mb.message(m).unwrap().rule_alert, "{text}");
        if let Some(folder) = moved {
            mb.move_message(m, folder).unwrap();
        }
        fetched(mb, m, text);
        mb.run_waiting_rules(m, &clock());
        mb.message(m).unwrap().rule_alert
    };
    assert!(arrived(&mut mb, "The invoice, in full.", None));
    assert!(!arrived(&mut mb, "Nothing to pay.", None), "the rule doesn't apply");
    assert!(!arrived(&mut mb, "The invoice, in full.", Some(kept)), "moved by the owner before it was fetched");
}

#[test]
fn the_waiting_rules_let_alone_a_message_moved_away_and_back_before_it_was_fetched() {
    let rule = Rule { conditions: vec![Condition::BodyContains(words("invoice"))], actions: vec![Action::Delete], ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![rule]);
    let m = listed(&mut mb, inbox);
    mb.apply_rules(m, &clock());
    mb.move_message(m, kept).unwrap();
    mb.move_message(m, inbox).unwrap();
    fetched(&mut mb, m, "The invoice, in full.");
    assert!(mb.run_waiting_rules(m, &clock()).is_empty());
    let got = mb.message(m).unwrap();
    assert!(got.folder == inbox && got.rules_waiting.is_none());
}

/// Mail whose header lines weren't kept as they came (downloaded before a header rule, or by
/// 0.15.0 and earlier): an exception that looks for a word in the header can't be told, and the
/// rule doesn't act (#566).
#[test]
fn a_header_exception_on_mail_read_before_the_lines_were_kept_cant_be_told() {
    let rule = Rule {
        enabled: true,
        conditions: vec![Condition::SubjectContains(words("report"))],
        exceptions: vec![Condition::HeaderContains(words("x-keep"))],
        actions: vec![Action::Delete],
        ..Default::default()
    };
    let m = Message { subject: "Report".into(), headers: vec![("X-Mailer".into(), "Harbor".into())], ..Default::default() };
    assert!(m.read_header.is_empty());
    assert!(!rule.matches(&m), "acts past an exception it can't tell");
    assert!(rule.undecided_in(&m, &crate::Matching::default()));
}

/// A rule copies new mail into another account's folder and waits for the message to be here
/// whole. Meanwhile the owner renames a category the message carries: the copy is still made once
/// it is here, as without the rename. The rename is the owner's, not a change the rules that acted
/// may have read; a flag set meanwhile still holds the copy back (#566).
#[test]
fn a_rename_meanwhile_keeps_a_waiting_copy_into_another_account() {
    for (rename, flag) in [(false, false), (true, false), (true, true)] {
        let (mut mb, inbox, _) = mailbox(vec![]);
        let a = mb.accounts[0].id;
        let b = mb.add_account(Account { email: "bea@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
        let theirs = mb.add_folder(b, None, "From Ada").unwrap();
        mb.categories = vec![Category { name: "Work".into(), color: Rgb(200, 0, 0) }];
        let copy = Rule {
            id: 1,
            enabled: true,
            account: a,
            conditions: vec![Condition::SubjectContains(words("report"))],
            actions: vec![Action::CopyTo(theirs)],
            ..Default::default()
        };
        mb.rules.push(copy);
        let m = listed(&mut mb, inbox);
        mb.message_mut(m).unwrap().categories = vec!["Work".into()];
        mb.apply_rules(m, &clock());
        assert!(mb.message(m).unwrap().rules_waiting.is_some(), "the copy waits for the message");
        if rename {
            mb.rename_category(a, "Work", "Office").unwrap();
        }
        if flag {
            mb.message_mut(m).unwrap().flag = FlagStatus::Flagged;
        }
        fetched(&mut mb, m, "About the report");
        mb.run_waiting_rules(m, &clock());
        assert_eq!(mb.messages_in(theirs).count(), usize::from(!flag), "renamed meanwhile: {rename}, flagged: {flag}");
    }
}

/// A Microsoft account's mail that a rule moves into an Exchange server account's folder waits for
/// the download, as a copy does: that move is made of the whole message. Into another Microsoft
/// account it needn't (the mail comes down as it is moved), nor into one of its own folders.
#[test]
fn a_move_from_a_microsoft_account_waits_only_when_it_goes_into_an_exchange_account() {
    for (into, waits) in [(AccountKind::Exchange, true), (AccountKind::Microsoft, false)] {
        let (mut mb, inbox, _) = mailbox(vec![]);
        let a = mb.accounts[0].id;
        mb.account_mut(a).unwrap().kind = AccountKind::Microsoft;
        let b = mb.add_account(Account { email: "bea@example.org".into(), kind: into, ..Default::default() });
        let theirs = mb.add_folder(b, None, "From Ada").unwrap();
        let rule = Rule {
            id: 1,
            enabled: true,
            account: a,
            conditions: vec![Condition::SubjectContains(words("report"))],
            actions: vec![Action::MoveTo(theirs)],
            ..Default::default()
        };
        mb.rules.push(rule);
        let m = listed(&mut mb, inbox);
        mb.apply_rules(m, &clock());
        assert_eq!(mb.message(m).unwrap().rules_waiting.is_some(), waits, "into {into:?}: waits for the download");
        if waits {
            assert_eq!(mb.message(m).unwrap().folder, inbox, "not moved before it is here whole");
        }
    }
}

/// Mail found (its server had it before) is the same: a move into another Exchange account's
/// folder waits for the download, and the rule's mark waits with it. It is not marked read alone
/// with the move refused as "not downloaded yet" and nothing left to make it.
#[test]
fn found_mail_a_rule_moves_into_an_exchange_account_waits_with_its_marks_for_the_download() {
    let (mut mb, inbox, _) = mailbox(vec![]);
    let a = mb.accounts[0].id;
    mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
    let b = mb.add_account(Account { email: "bea@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let theirs = mb.add_folder(b, None, "From Ada").unwrap();
    let conditions = vec![Condition::SubjectContains(words("report"))];
    mb.rules.push(Rule {
        id: 1,
        enabled: true,
        account: a,
        conditions,
        actions: vec![Action::MarkRead, Action::MoveTo(theirs)],
        ..Default::default()
    });
    let m = listed(&mut mb, inbox);
    mb.apply_rules_found(m, &clock());
    let m = mb.message(m).unwrap();
    assert!(m.rules_waiting.is_some(), "the rule waits for the download");
    assert!(m.rules_waiting.as_ref().is_some_and(|w| w.found), "and it waits as found mail: a copy it waits to make is not made as new");
    assert!(!m.read && m.folder == inbox, "nothing is done to it before it is here whole");
}

/// Run Rules Now over mail still being downloaded (#3448), by a rule that moves it onto this
/// computer: the move waits for the message with the rule's mark, where it was marked read and left
/// in the Inbox for good. Whether all the rules are run or that one alone, on mail that waited
/// already or not.
#[test]
fn run_rules_now_on_mail_not_downloaded_yet_moves_it_once_it_is() {
    for alone in [true, false] {
        for arrived in [true, false] {
            let (mut mb, inbox, id, theirs) = moving_rule(AccountKind::Exchange, AccountKind::Local);
            if arrived {
                mb.apply_rules(id, &clock());
            }
            for _ in 0..2 {
                if alone {
                    assert!(!mb.run_rule(id, 1, &clock()));
                } else {
                    assert!(mb.run_rules(id, true, &clock()).is_empty());
                }
                let m = mb.message(id).unwrap();
                assert!(!m.read && m.folder == inbox, "nothing is done to it before it is here whole");
                assert_eq!(m.rules_waiting.as_ref().map(|w| w.rules.len()), Some(1));
            }
            fetched(&mut mb, id, "About the report");
            assert_eq!(mb.run_waiting_rules(id, &clock()).len(), 1);
            let m = mb.message(id).unwrap();
            assert!(m.read && m.folder == theirs, "moved, with its mark: alone {alone}, arrived {arrived}");
        }
    }
}

/// An account of kind `from` with a message listed in its Inbox (the server's "S1"), and a rule that
/// marks it read and moves it into a folder of an account of kind `to`: the mailbox, the Inbox, the
/// message and that folder.
fn moving_rule(from: AccountKind, to: AccountKind) -> (Mailbox, Id, Id, Id) {
    let (mut mb, inbox, _) = mailbox(vec![]);
    let a = mb.accounts[0].id;
    mb.account_mut(a).unwrap().kind = from;
    let b = mb.add_account(Account { email: "bea@example.org".into(), kind: to, ..Default::default() });
    let theirs = mb.add_folder(b, None, "From Ada").unwrap();
    mb.rules.push(Rule {
        id: 1,
        enabled: true,
        account: a,
        conditions: vec![Condition::SubjectContains(words("report"))],
        actions: vec![Action::MarkRead, Action::MoveTo(theirs)],
        ..Default::default()
    });
    let id = listed(&mut mb, inbox);
    mb.message_mut(id).unwrap().server = Some(crate::sync::ServerMessage { id: "S1".into(), folder: "F1".into(), ..Default::default() });
    (mb, inbox, id, theirs)
}

/// #3448: a rule moves mail its server only listed into an Exchange server account at once, with its
/// mark, as it arrives, as it is found or by Run Rules Now: the rest is fetched from the server it
/// comes from, which keeps the original meanwhile.
#[test]
fn a_rule_moves_mail_not_downloaded_yet_into_an_exchange_account_at_once() {
    for from in [AccountKind::Exchange, AccountKind::Microsoft] {
        for how in 0..4 {
            let (mut mb, _, id, theirs) = moving_rule(from, AccountKind::Exchange);
            let a = mb.accounts[0].id;
            match how {
                0 => assert_eq!(mb.apply_rules(id, &clock()).len(), 1),
                1 => assert_eq!(mb.apply_rules_found(id, &clock()).len(), 1),
                2 => assert_eq!(mb.run_rules(id, true, &clock()).len(), 1),
                _ => assert!(mb.run_rule(id, 1, &clock())),
            }
            let m = mb.message(id).unwrap();
            assert!(m.read && m.folder == theirs && m.unfetched && m.server.is_none() && m.rules_waiting.is_none(), "{from:?} {how}");
            assert!(m.moving_out.as_ref().is_some_and(|out| out.account == a && out.id == "S1"));
            assert!(mb.fetchable(m) && mb.fetched_from(m) == a);
            assert_eq!(mb.queued.iter().filter(|q| matches!(q, Queued::PlaceMessage { message, .. } if *message == id)).count(), 1);
        }
    }
}

/// #3453 review: a rule that waits since the mail came, and that the owner then runs by itself, is
/// the owner's: the mail is downloaded for it, and it acts as one run does, though its server has it.
/// The others that wait stay as they were.
#[test]
fn a_rule_that_waits_already_is_the_owners_once_it_is_run_by_itself() {
    let (mut mb, _, id, theirs) = moving_rule(AccountKind::Exchange, AccountKind::Local);
    let second = Rule { id: 2, name: "Second".into(), ..mb.rules[0].clone() };
    mb.rules.push(second);
    mb.apply_rules(id, &clock());
    let waits = |mb: &Mailbox| mb.message(id).unwrap().rules_waiting.as_deref().cloned().unwrap();
    assert!(!waits(&mb).wanted());
    assert!(!mb.run_rule(id, 1, &clock()));
    let now = waits(&mb);
    assert!(now.wanted() && !now.asked, "of that rule alone");
    assert_eq!(now.rules.iter().map(|w| (w.rule, w.asked)).collect::<Vec<_>>(), [(1, true), (2, false)]);
    let json = serde_json::to_string(&now).unwrap();
    assert_eq!(serde_json::from_str::<RulesWaiting>(&json).unwrap(), now, "kept in the file");
    fetched(&mut mb, id, "About the report");
    assert_eq!(mb.run_waiting_rules(id, &clock()).len(), 1);
    assert_eq!(mb.message(id).unwrap().folder, theirs);
}

/// #3453 review: mail listed as larger than an Exchange server account downloads is not moved into
/// another account ahead of a download that never comes: it stays where it is, with its marks.
#[test]
fn mail_too_large_to_download_is_not_moved_before_it_is_here() {
    for (size, marked) in [(crate::MAX_EWS_MESSAGE + 1, 0), (10, crate::MAX_EWS_MESSAGE + 1)] {
        let (mut mb, inbox, id, theirs) = moving_rule(AccountKind::Exchange, AccountKind::Exchange);
        let m = mb.message_mut(id).unwrap();
        m.server.as_mut().unwrap().size = size;
        m.not_downloaded = marked;
        assert!(mb.apply_rules(id, &clock()).is_empty() && !mb.run_rule(id, 1, &clock()));
        assert!(mb.move_message(id, theirs).is_err(), "nor by hand");
        let m = mb.message(id).unwrap();
        assert!(m.folder == inbox && !m.read && m.moving_out.is_none() && mb.queued.is_empty());
    }
}

/// A move that waits for the download is a barrier for the rules after it: one that would move the
/// mail into another account (an IMAP account fetches it first) does not, ahead of the first,
/// which may have stopped it.
#[test]
fn a_move_that_waits_for_the_download_keeps_later_rules_from_moving_the_mail_out_ahead_of_it() {
    let (mut mb, inbox, _) = mailbox(vec![]);
    let a = mb.accounts[0].id;
    mb.account_mut(a).unwrap().kind = AccountKind::Microsoft;
    let b = mb.add_account(Account { email: "bea@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let c = mb.add_account(Account { email: "cy@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    let into_b = mb.add_folder(b, None, "From Ada").unwrap();
    let into_c = mb.add_folder(c, None, "From Ada").unwrap();
    for (n, folder) in [into_b, into_c].into_iter().enumerate() {
        let conditions = vec![Condition::SubjectContains(words("report"))];
        let actions = if n == 0 { vec![Action::CopyTo(folder), Action::MoveTo(folder)] } else { vec![Action::MoveTo(folder)] };
        mb.rules.push(Rule { id: n as Id + 1, enabled: true, account: a, conditions, actions, ..Default::default() });
    }
    let m = listed(&mut mb, inbox);
    mb.message_mut(m).unwrap().server = Some(crate::sync::ServerMessage { id: "S1".into(), folder: "F1".into(), ..Default::default() });
    mb.apply_rules(m, &clock());
    let m = mb.message(m).unwrap();
    assert_eq!(m.folder, inbox, "the second rule moves nothing out ahead of the first");
    assert!(m.rules_waiting.as_ref().is_some_and(|w| w.rules.iter().any(|r| r.rule == 1)), "the first waits");
}

/// A message downloaded before whose server has another version of it says so in the file until
/// that version is here ([`Message::stale`]); a file from before has none.
#[test]
fn a_message_whose_server_has_another_version_of_it_says_so_in_the_file() {
    let m = Message { id: 3, stale: true, ..Default::default() };
    let json = serde_json::to_string(&m).unwrap();
    assert!(json.contains(r#""stale":true"#), "{json}");
    assert!(serde_json::from_str::<Message>(&json).unwrap().stale);
    assert!(!serde_json::from_str::<Message>(r#"{"id": 3}"#).unwrap().stale);
    assert!(!serde_json::to_string(&Message::default()).unwrap().contains("stale"));
}

/// A message whose header lines kept as they came ran past 64 KB says so in the file, beside the
/// lines ([`Message::read_header_cut`]); a file from before has none.
#[test]
fn a_message_whose_lines_kept_as_they_came_were_cut_says_so_in_the_file() {
    let m = Message { id: 3, read_header: "To: a@example.org\n".into(), read_header_cut: true, ..Default::default() };
    let json = serde_json::to_string(&m).unwrap();
    assert!(json.contains(r#""readHeaderCut":true"#), "{json}");
    assert!(serde_json::from_str::<Message>(&json).unwrap().read_header_cut);
    assert!(!serde_json::from_str::<Message>(r#"{"id": 3, "readHeader": "To: a@example.org\n"}"#).unwrap().read_header_cut);
    assert!(!serde_json::to_string(&Message::default()).unwrap().contains("readHeaderCut"));
}

/// The mark goes with the lines: mail that comes to an account no header rule is for keeps
/// neither, also when none of its lines fitted.
#[test]
fn the_mark_that_the_lines_were_cut_goes_with_them() {
    let (mut mb, inbox, _) = mailbox(vec![]);
    for lines in ["To: a@example.org\n", ""] {
        let id = mb.add_message(Message { folder: inbox, read_header: lines.into(), read_header_cut: true, ..Default::default() }).unwrap();
        let m = mb.message(id).unwrap();
        assert!(m.read_header.is_empty() && !m.read_header_cut, "{lines:?}");
    }
}

/// A copy of a message waiting for its server's other version ([`Message::stale`]) has no server's
/// version of its own to wait for: the rules read it as it is here, as they read any copy (#566).
#[test]
fn a_copy_of_a_message_waiting_for_its_new_version_doesnt_wait() {
    let rule = Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![Action::MarkRead], ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![rule]);
    let id = listed(&mut mb, inbox);
    fetched(&mut mb, id, "The report");
    mb.message_mut(id).unwrap().stale = true;
    let copy = mb.copy_message_marked(id, kept, 1).unwrap();
    let copy = mb.message(copy).unwrap();
    assert!(!copy.stale && mb.message(id).unwrap().stale);
    let how = Matching { me: "ada@example.org", ..Default::default() };
    assert!(mb.rules[0].matches_in(copy, &how) && !mb.rules[0].undecided_in(copy, &how));
}

/// A hostile file's header lines kept as they came are cut when it opens, after the last whole
/// line that fits, and said to be cut: a rule with words in the header can't tell of a word it
/// doesn't find in them. Lines that fit are left as they are.
#[test]
fn a_hostile_file_cannot_load_too_many_header_lines() {
    let line = "X-Filler: ééééééééééééééééééééééééééééééé\n";
    let lines = line.repeat(MAX_READ_HEADER / line.len() + 2);
    let json = serde_json::json!({
        "accounts": [{"id": 1, "name": "A"}],
        "folders": [{"id": 5, "account": 1, "name": "Inbox", "kind": "inbox"}],
        "messages": {
            "3": {"id": 3, "folder": 5, "subject": "ok", "readHeader": lines},
            "4": {"id": 4, "folder": 5, "readHeader": "To: a@example.org\n"}
        },
        "nextId": 9
    });
    let mut mb: Mailbox = serde_json::from_value(json).unwrap();
    let fixed = mb.repair();
    assert!(fixed.iter().any(|f| f.contains("header lines")), "{fixed:?}");
    let m = mb.message(3).unwrap();
    assert!(m.read_header.len() <= MAX_READ_HEADER && m.read_header.len() > MAX_READ_HEADER - line.len(), "{}", m.read_header.len());
    assert!(m.read_header.ends_with('\n') && m.read_header.lines().all(|l| format!("{l}\n") == line));
    assert!(m.read_header_cut);
    let rule = Rule { enabled: true, conditions: vec![Condition::HeaderContains(words("no-such-word"))], ..Default::default() };
    assert!(rule.undecided_in(m, &Matching { me: "a@example.org", ..Default::default() }));
    let short = mb.message(4).unwrap();
    assert!(short.read_header == "To: a@example.org\n" && !short.read_header_cut);
}

/// #2804: a device with limits gets new IMAP mail as its start. A rule that copies it within its
/// account waits until it is here whole, and copies it once.
#[test]
fn a_copy_within_an_imap_account_waits_for_the_whole_message_on_a_device() {
    for limits in [Some(DeviceLimits::phone(None)), None] {
        let (mut mb, _, _) = mailbox(vec![]);
        mb.device_limits = limits;
        let account = mb.add_account(Account { email: "bea@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
        let inbox = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let kept = mb.add_folder(account, None, "Reports").unwrap();
        let rule = |id, actions| Rule {
            id,
            enabled: true,
            account,
            conditions: vec![Condition::SubjectContains(words("report"))],
            actions,
            ..Default::default()
        };
        mb.rules = vec![rule(1, vec![Action::CopyTo(kept)]), rule(2, vec![Action::MarkRead])];
        let m = listed(&mut mb, inbox);
        mb.message_mut(m).unwrap().account = account;
        mb.apply_imap_rules_told(m, true, false, &clock());
        assert!(mb.message(m).unwrap().read, "the rule after it doesn't wait");
        assert_eq!(mb.messages_in(kept).count(), 0);
        assert_eq!(mb.message(m).unwrap().rules_waiting.is_some(), limits.is_some(), "on a computer a preview is older mail");
        fetched(&mut mb, m, "The report, in full.");
        mb.run_rules_due(m, &clock());
        mb.run_rules_due(m, &clock());
        let copies: Vec<_> = mb.messages_in(kept).collect();
        assert_eq!(copies.len(), usize::from(limits.is_some()));
        assert!(copies.iter().all(|c| !c.unfetched && c.body.text == "The report, in full."));
        // One here whole as it arrives is copied at once, and only then.
        let whole = listed(&mut mb, inbox);
        (mb.message_mut(whole).unwrap().account, mb.message_mut(whole).unwrap().unfetched) = (account, false);
        mb.apply_imap_rules_told(whole, true, false, &clock());
        mb.run_rules_due(whole, &clock());
        assert_eq!(mb.messages_in(kept).count(), usize::from(limits.is_some()) + 1);
    }
}

/// #3453 review: one rule run alone that can't tell before the message is downloaded (it reads its
/// text) waits for it, as with all the rules run, and is the owner's.
#[test]
fn a_rule_run_alone_that_cant_tell_yet_waits_for_the_download() {
    for says in ["About the invoice", "Something else"] {
        let reads = Rule { conditions: vec![Condition::BodyContains(words("invoice"))], actions: vec![Action::MarkRead], ..Default::default() };
        let (mut mb, inbox, _) = mailbox(vec![reads]);
        let a = mb.accounts[0].id;
        mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
        let id = listed(&mut mb, inbox);
        assert!(!mb.run_rule(id, 1, &clock()));
        assert!(mb.message(id).unwrap().rules_waiting.as_ref().is_some_and(|w| w.wanted()));
        fetched(&mut mb, id, says);
        mb.run_waiting_rules(id, &clock());
        let m = mb.message(id).unwrap();
        assert_eq!((m.read, m.rules_waiting.is_none()), (says.contains("invoice"), true), "{says}");
    }
}

/// #3453 review: Run Rules Now of the rules for every account leaves the account's own that wait
/// since the message came waiting, as they did.
#[test]
fn all_accounts_rules_run_now_keep_the_accounts_own_that_wait() {
    let reads = |word: &str, action| Rule { conditions: vec![Condition::BodyContains(words(word))], actions: vec![action], ..Default::default() };
    let (mut mb, inbox, kept) = mailbox(vec![reads("report", Action::MarkRead), reads("report", Action::Flag)]);
    let a = mb.accounts[0].id;
    mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
    let copies = Rule { id: 3, enabled: true, account: a, actions: vec![Action::CopyTo(kept)], ..reads("report", Action::Flag) };
    (mb.rules[0].account, mb.rules[1].account) = (a, 0);
    mb.rules.push(copies);
    let id = listed(&mut mb, inbox);
    mb.message_mut(id).unwrap().body.text.clear();
    mb.apply_rules_found(id, &clock());
    mb.apply_rules(id, &clock());
    let waiting = |mb: &Mailbox| {
        let w = mb.message(id).unwrap().rules_waiting.clone().unwrap();
        (w.asked, w.rules.iter().map(|r| (r.rule, r.asked)).collect::<Vec<_>>())
    };
    assert_eq!(waiting(&mb), (false, vec![(2, false), (1, false), (3, false)]));
    mb.run_rules_among(id, |r| r.account == 0, &clock());
    assert_eq!(waiting(&mb), (false, vec![(2, true), (1, false), (3, false)]));
    fetched(&mut mb, id, "About the report");
    assert_eq!(mb.run_rules_due(id, &clock()).len(), 3);
    let m = mb.message(id).unwrap();
    assert!(m.read && m.flag != FlagStatus::None && mb.messages_in(kept).count() == 1);
}

/// #3453 review: an online archive's mail has its owner's rules once it is downloaded, when the owner
/// ran them on it.
#[test]
fn rules_run_now_on_an_archives_mail_act_once_it_is_downloaded() {
    for alone in [true, false] {
        let reads = Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![Action::MarkRead], ..Default::default() };
        let (mut mb, _, _) = mailbox(vec![reads]);
        let a = mb.accounts[0].id;
        mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
        mb.rules[0].account = a;
        let archive = mb.add_archive(a).unwrap();
        let folder = mb.add_folder(archive, None, "Old mail").unwrap();
        let id = listed(&mut mb, folder);
        let m = mb.message_mut(id).unwrap();
        m.account = archive;
        // (Its preview says nothing: only the download can tell.)
        m.body.text.clear();
        if alone {
            mb.run_rule(id, 1, &clock());
        } else {
            mb.run_rules(id, true, &clock());
        }
        assert!(mb.message(id).unwrap().rules_waiting.is_some(), "alone: {alone}");
        fetched(&mut mb, id, "About the report");
        mb.run_rules_due(id, &clock());
        assert!(mb.message(id).unwrap().read, "alone: {alone}");
    }
}

/// #3453 review: what somebody changed on a message before Run Rules Now ran some of its rules is
/// still a change for the others that wait: they put nothing on another account's server.
#[test]
fn rules_run_now_dont_hide_a_change_made_while_others_wait() {
    let reads = |action| Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![action], ..Default::default() };
    for (changed, alone) in [(true, true), (true, false), (false, true), (false, false)] {
        let (mut mb, inbox, _) = mailbox(vec![reads(Action::MarkRead), reads(Action::Flag)]);
        let a = mb.accounts[0].id;
        mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
        let b = mb.add_account(Account { email: "ada@example.net".into(), kind: AccountKind::Microsoft, ..Default::default() });
        let theirs = mb.folder_of_kind(b, FolderKind::Inbox).unwrap();
        mb.rules[1].account = a;
        mb.rules[1].actions = vec![Action::CopyTo(theirs)];
        let id = listed(&mut mb, inbox);
        mb.message_mut(id).unwrap().body.text.clear();
        mb.apply_rules(id, &clock());
        if changed {
            mb.message_mut(id).unwrap().importance = Importance::High;
        }
        if alone {
            mb.run_rule(id, 1, &clock());
        } else {
            mb.run_rules_among(id, |r| r.account == 0, &clock());
        }
        fetched(&mut mb, id, "About the report");
        mb.run_rules_due(id, &clock());
        assert!(mb.message(id).unwrap().read);
        assert_eq!(mb.messages_in(theirs).count(), usize::from(!changed), "changed: {changed}, alone: {alone}");
    }
}

/// #3453 review: Run Rules Now of some rules over a message whose text there is no time to read
/// leaves the others that wait for it waiting, and all of them act once it is read.
#[test]
fn rules_run_now_with_no_time_to_read_keep_the_others_that_wait() {
    let reads = |action| Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![action], ..Default::default() };
    let (mut mb, inbox, _) = mailbox(vec![reads(Action::MarkRead), reads(Action::Flag)]);
    let a = mb.accounts[0].id;
    mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
    mb.rules[1].account = a;
    let id = listed(&mut mb, inbox);
    mb.message_mut(id).unwrap().body.text.clear();
    mb.apply_rules(id, &clock());
    fetched(&mut mb, id, "");
    mb.message_mut(id).unwrap().body.html = Some("<p>About the report</p>".into());
    mb.rule_work = Some(RuleWork { left: 0, fresh: false });
    mb.run_rules_among(id, |r| r.account == 0, &clock());
    let waiting = mb.message(id).unwrap().rules_waiting.clone().unwrap();
    assert_eq!(waiting.rules.iter().map(|w| (w.rule, w.asked)).collect::<Vec<_>>(), [(1, true), (2, false)]);
    mb.rule_work = None;
    mb.run_rules_due(id, &clock());
    let m = mb.message(id).unwrap();
    assert!(m.read && m.flag == FlagStatus::Flagged && m.rules_waiting.is_none());
}

/// #3453 review: the rule the owner runs acts on the message as it is then, a change made while it
/// waited or not; and what it changes is no change to the others that wait.
#[test]
fn a_rule_run_now_acts_in_full_and_its_marks_dont_stop_the_others() {
    for alone in [true, false] {
        let reads = |action| Rule { conditions: vec![Condition::BodyContains(words("report"))], actions: vec![action], ..Default::default() };
        let flags = Rule { conditions: vec![Condition::SubjectContains(words("report"))], actions: vec![Action::Flag], ..Default::default() };
        let (mut mb, inbox, _) = mailbox(vec![reads(Action::MarkRead), reads(Action::MarkRead), flags]);
        let a = mb.accounts[0].id;
        mb.account_mut(a).unwrap().kind = AccountKind::Exchange;
        let b = mb.add_account(Account { email: "ada@example.net".into(), kind: AccountKind::Microsoft, ..Default::default() });
        let theirs = mb.folder_of_kind(b, FolderKind::Inbox).unwrap();
        (mb.rules[0].actions, mb.rules[1].actions) = (vec![Action::CopyTo(theirs)], vec![Action::CopyTo(theirs)]);
        (mb.rules[1].account, mb.rules[2].enabled) = (a, false);
        let id = listed(&mut mb, inbox);
        mb.message_mut(id).unwrap().body.text.clear();
        mb.apply_rules(id, &clock());
        // The rule that flags it, run now, leaves both copies to be made; so does what somebody did
        // before the first of them was run now, for that one alone.
        mb.rules[2].enabled = true;
        mb.run_rules_among(id, |r| r.id == 3, &clock());
        assert_eq!(mb.message(id).unwrap().flag, FlagStatus::Flagged);
        let mut other = mb.clone();
        fetched(&mut other, id, "About the report");
        other.run_rules_due(id, &clock());
        assert_eq!(other.messages_in(theirs).count(), 2);
        mb.message_mut(id).unwrap().importance = Importance::High;
        if alone {
            mb.run_rule(id, 1, &clock());
        } else {
            mb.run_rules_among(id, |r| r.id == 1, &clock());
        }
        fetched(&mut mb, id, "About the report");
        mb.run_rules_due(id, &clock());
        assert_eq!(mb.messages_in(theirs).count(), 1, "alone: {alone}");
    }
}

/// #3453 review: a message whose rules had no time to read it, and that the owner runs them on
/// meanwhile, isn't copied a second time when they have their turn.
#[test]
fn rules_run_now_dont_run_again_at_their_turn() {
    let (mut mb, inbox, kept) = mailbox(vec![]);
    let copy = Rule {
        id: 1,
        enabled: true,
        conditions: vec![Condition::BodyContains(words("report"))],
        actions: vec![Action::CopyTo(kept)],
        ..Default::default()
    };
    mb.rules.push(copy);
    let id = listed(&mut mb, inbox);
    fetched(&mut mb, id, "");
    mb.message_mut(id).unwrap().body.html = Some("<p>About the report</p>".into());
    mb.rule_work = Some(RuleWork { left: 0, fresh: false });
    mb.apply_rules(id, &clock());
    assert!(mb.message(id).unwrap().rules_waiting.is_some());
    mb.rule_work = None;
    mb.run_rules(id, true, &clock());
    assert_eq!(mb.messages_in(kept).count(), 1);
    mb.run_rules_due(id, &clock());
    assert_eq!(mb.messages_in(kept).count(), 1);
    assert!(mb.message(id).unwrap().rules_waiting.is_none());
}

/// #3453 review: run now over a message of which only the start is here, a rule whose copy can't be
/// made of that waits on, and makes it once the message is whole.
#[test]
fn a_rule_run_now_whose_copy_is_refused_waits_on() {
    for alone in [true, false] {
        let copy = Rule { conditions: vec![Condition::SubjectContains(words("report"))], ..Default::default() };
        let (mut mb, inbox, kept) = mailbox(vec![copy]);
        let account = mb.accounts[0].id;
        mb.account_mut(account).unwrap().kind = AccountKind::Imap;
        mb.device_limits = Some(DeviceLimits::phone(Some(64 << 20)));
        mb.rules[0].actions = vec![Action::CopyTo(kept)];
        let id = listed(&mut mb, inbox);
        mb.apply_rules(id, &clock());
        assert!(mb.message(id).unwrap().rules_waiting.is_some());
        if alone {
            mb.run_rule(id, 1, &clock());
        } else {
            mb.run_rules(id, true, &clock());
        }
        assert_eq!(mb.messages_in(kept).count(), 0, "alone: {alone}");
        fetched(&mut mb, id, "About the report");
        mb.run_rules_due(id, &clock());
        assert_eq!(mb.messages_in(kept).count(), 1, "alone: {alone}");
        mb.run_rules_due(id, &clock());
        assert_eq!(mb.messages_in(kept).count(), 1, "alone: {alone}");
    }
}
