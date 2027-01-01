// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The messages a search looks at ([`crate::list::messages_in_view`]) are those a walk over
//! every message finds in view ([`crate::list::in_view`]), in the order it meets them, for every
//! scope, from every folder, whether or not the session has the folders counted (#2594).

use mailcraft_model::Id;

use crate::*;

const NOW: i64 = 1_791_993_600;

/// What a walk over every message finds in view, in the order it meets them.
fn walked(s: &Session) -> Vec<Id> {
    let in_view = crate::list::in_view(s);
    s.mailbox.messages.values().filter(|m| in_view(m)).map(|m| m.id).collect()
}

fn looked_at(s: &Session) -> Vec<Id> {
    crate::list::messages_in_view(s).map(|m| m.id).collect()
}

#[test]
fn a_search_looks_at_what_a_walk_over_every_message_finds_in_view_in_its_order() {
    let mut s = Session::at(sample::mailbox(NOW, 0), NOW, 0);
    // A message in every folder, Deleted Items and Junk E-mail among them, so each scope leaves
    // out or takes in something of its own.
    let template = s.mailbox.messages.values().find(|m| !m.draft).map(|m| (**m).clone()).unwrap();
    let folders: Vec<Id> = s.mailbox.folders.iter().map(|f| f.id).collect();
    for (i, folder) in folders.iter().enumerate() {
        let mut m = template.clone();
        (m.id, m.folder, m.subject) = (0, *folder, format!("invoice {i}"));
        s.mailbox.add_message(m).unwrap();
    }
    s.view.search = "invoice".into();
    for counted in [false, true] {
        if counted {
            let _ = s.folder_counts();
        }
        for folder in &folders {
            s.view.folder = *folder;
            for scope in [Scope::Folder, Scope::Subfolders, Scope::Mailbox, Scope::Everywhere] {
                s.view.scope = scope;
                assert_eq!(s.fresh_counts().is_some(), counted);
                assert_eq!(looked_at(&s), walked(&s), "{scope:?} from folder {folder}, counted: {counted}");
            }
        }
    }
}

/// Everything the list says: its rows, which are only kept, how much isn't fetched.
fn said(s: &Session) -> (Vec<crate::list::Row>, std::collections::BTreeSet<Id>, usize) {
    let none = std::collections::HashMap::new();
    let (rows, kept, unfetched, _) = crate::list::listing(s, &none, &none, &mut mailcraft_model::shown::ShownBudget::none());
    (rows, kept.into_iter().collect(), unfetched)
}

/// Two accounts, one of them Gmail's, whose mail tells apart every field a list reads.
fn two_accounts() -> (Session, [Id; 2]) {
    use mailcraft_model::{FlagStatus, FolderKind, GmailCategory, Importance, Mailbox, Message};
    let mut s = Session::at(Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example"), NOW, 0);
    let first = s.mailbox.accounts[0].id;
    let servers = serde_json::json!({"email": "ada@mail.example", "incoming": {"host": "imap.gmail.com"}, "outgoing": {"host": "smtp.gmail.com"}});
    let second = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    let mut mb = std::mem::take(&mut s.mailbox);
    let inboxes = [first, second].map(|a| mb.folder_of_kind(a, FolderKind::Inbox).unwrap());
    let sents = [first, second].map(|a| mb.folder_of_kind(a, FolderKind::Sent).unwrap());
    for i in 0..6_000i64 {
        let of = usize::from(i % 4 == 3);
        let m = Message {
            account: [first, second][of],
            folder: if i % 7 == 0 { sents[of] } else { inboxes[of] },
            subject: format!("Topic {}", i % 900),
            received: if i % 13 == 0 { 0 } else { NOW - i * 5_000 },
            date: NOW - i * 5_000,
            read: i % 3 != 0,
            flag: [FlagStatus::None, FlagStatus::Flagged, FlagStatus::Complete][(i % 5).min(2) as usize],
            importance: [Importance::Normal, Importance::High, Importance::Low][(i % 11).min(2) as usize],
            pinned: i % 500 == 0,
            // Snoozed mail that came back (#949): on top of a list by date while it is unread.
            snooze: (i % 211 == 7).then(|| mailcraft_model::Snooze { until: NOW, returned: Some(NOW), ..Default::default() }).into(),
            unfetched: i % 2 == 0,
            gmail_category: (of == 1).then_some(if i % 8 == 3 { GmailCategory::Promotions } else { GmailCategory::Primary }),
            ..Message::default()
        };
        mb.add_message(m).unwrap();
    }
    (Session::at(mb, NOW, 0), inboxes)
}

/// The list is the same of mail put away in memory, and one arranged by date or importance leaves
/// it put away: it is worked out again at each change (#2883). Each list is first worked out of
/// mail that was never put away.
#[test]
fn a_list_is_the_same_of_mail_put_away_and_leaves_it_so() {
    use crate::{Filter, SortBy};
    use mailcraft_model::{FolderKind, GmailCategory};
    let open = |s: &Session| s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count();
    // Which folder, over every account or not, and in which Gmail category.
    let views = [(0, false, None), (1, false, None), (1, false, Some(GmailCategory::Promotions)), (0, true, None)];
    let mut cases = Vec::new();
    for view in views {
        for sort in [SortBy::Date, SortBy::Importance, SortBy::Size, SortBy::From] {
            for filter in [Filter::All, Filter::Unread, Filter::Flagged, Filter::Attachments, Filter::ToMe] {
                for conversations in [true, false] {
                    cases.push((view, sort, filter, conversations));
                }
            }
        }
    }
    for counted in [false, true] {
        let (mut s, inboxes) = two_accounts();
        let look =
            |s: &mut Session,
             ((of, unified, category), sort, filter, conversations): ((usize, bool, Option<GmailCategory>), SortBy, Filter, bool)| {
                (s.view.folder, s.view.unified) = (inboxes[of], unified.then_some(FolderKind::Inbox));
                s.view.gmail = category.map(|c| (inboxes[of], c));
                (s.view.sort, s.view.filter, s.view.conversations) = (sort, filter, conversations);
                if counted {
                    let _ = s.folder_counts();
                }
                assert_eq!(s.fresh_counts().is_some(), counted);
            };
        let whole: Vec<_> = cases
            .iter()
            .map(|case| {
                look(&mut s, *case);
                said(&s)
            })
            .collect();
        assert_eq!(open(&s), s.mailbox.messages.chunks().len(), "none was put away yet");
        assert!(whole.iter().any(|(rows, ..)| rows.iter().any(|r| !r.others.is_empty())), "conversations go on in other folders");
        let sizes: std::collections::BTreeSet<usize> = whole.iter().map(|(rows, ..)| rows.len()).collect();
        assert!(sizes.len() > 8, "the views, filters and categories list different mail: {sizes:?}");
        for (case, whole) in cases.iter().zip(&whole) {
            look(&mut s, *case);
            s.look_at_mail(1);
            s.look_at_mail(1);
            while s.put_mail_away(usize::MAX) {}
            assert_eq!(open(&s), 0);
            let now = said(&s);
            let light = matches!(case.1, SortBy::Date | SortBy::Importance) && matches!(case.2, Filter::All | Filter::Unread | Filter::Flagged);
            assert!(!light || open(&s) == 0, "{case:?}, counted {counted}: {} opened", open(&s));
            assert!(now == *whole, "{case:?}, counted {counted}: another list");
        }
    }
}

/// A message read since it was selected stays in the list of unread mail, put away or not (#428).
#[test]
fn a_kept_message_stays_in_the_list_of_mail_put_away() {
    use crate::Filter;
    let (mut s, inboxes) = two_accounts();
    (s.view.folder, s.view.filter) = (inboxes[0], Filter::Unread);
    let rows = crate::list::rows(&s);
    let id = rows[3].id;
    s.sel.messages = vec![id];
    s.keep_selected(&rows);
    mailcraft_model::Mail::make_mut(s.mailbox.messages.get_mut(&id).unwrap()).read = true;
    let whole = said(&s);
    assert!(whole.1.contains(&id), "kept");
    s.look_at_mail(1);
    s.look_at_mail(1);
    while s.put_mail_away(usize::MAX) {}
    assert!(said(&s) == whole);
    assert!(s.mailbox.messages.chunks().values().all(|c| c.is_away()));
}
