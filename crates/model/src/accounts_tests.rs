// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The accounts in one place (#775): the rows of the list and the default account.

use crate::*;

/// An account at `email` of `kind`.
fn account(email: &str, kind: AccountKind) -> Account {
    Account { email: email.into(), kind, ..Default::default() }
}

/// A Microsoft account with a shared mailbox opened through it: the mailbox, the account, the
/// shared mailbox.
fn with_shared() -> (Mailbox, Id, Id) {
    let mut mb = Mailbox::default();
    let owner = mb.add_account(account("a@example.org", AccountKind::Microsoft));
    let shared = mb.add_shared_mailbox(owner, "team@example.org").unwrap();
    (mb, owner, shared)
}

/// A row is its account, and the default account is the first added wherever the owner puts it in
/// the folder pane: one row says so, and only one.
#[test]
fn one_row_is_the_default_account() {
    let mut mb = Mailbox::with_local_account("Ada Lovelace", "a@example.org");
    let a = mb.accounts[0].id;
    let b = mb.add_account(account("b@example.org", AccountKind::Microsoft));
    let shared = mb.add_shared_mailbox(b, "team@example.org").unwrap();
    let defaults = |mb: &Mailbox| mb.account_rows().iter().filter(|row| row.is_default()).map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(defaults(&mb), [a]);
    mb.move_account(a, None).unwrap();
    assert_eq!(mb.account_rows().iter().map(|row| row.id).collect::<Vec<_>>(), [b, shared, a]);
    assert_eq!(defaults(&mb), [a]);
    assert!(mb.default_account_row().is_some_and(|row| row.id == a && row.is_default()));
    assert_eq!(mb.account_row(b).map(|row| (row.email.clone(), row.is_default())), Some(("b@example.org".into(), false)));
    assert!(mb.account_row(424_242).is_none());
    for row in mb.account_rows() {
        assert!(std::ptr::eq(row.account(), mb.account(row.id).unwrap()));
    }
    // Two accounts with one id, as a file may have them: the first added is the default.
    mb.accounts[1].id = a;
    assert_eq!(mb.account_rows().iter().filter(|row| row.is_default()).map(|row| row.email.clone()).collect::<Vec<_>>(), ["a@example.org"]);
    mb.accounts.clear();
    assert!(mb.default_account_row().is_none() && mb.account_rows().is_empty());
}

/// The rows are the accounts of the folder pane's list, in its order, and the default account's
/// row is the default account: after a move, with a shared mailbox whose owner is gone, and with
/// two accounts of one id.
#[test]
fn the_rows_are_the_accounts_in_order() {
    let same = |mb: &Mailbox, when: &str| {
        let (rows, accounts) = (mb.account_rows(), mb.accounts_in_order());
        assert_eq!(rows.len(), accounts.len(), "{when}");
        assert!(rows.iter().zip(&accounts).all(|(row, a)| std::ptr::eq(row.account(), *a)), "{when}");
        match (mb.default_account_row(), mb.default_account()) {
            (Some(row), Some(a)) => assert!(std::ptr::eq(row.account(), a), "{when}"),
            (row, a) => assert!(row.is_none() && a.is_none(), "{when}"),
        }
    };
    same(&Mailbox::default(), "no account");
    let (mut mb, owner, shared) = with_shared();
    let last = mb.add_account(account("b@example.org", AccountKind::Imap));
    same(&mb, "as added");
    mb.move_account(last, Some(owner)).unwrap();
    same(&mb, "moved");
    assert_eq!(mb.account_rows().iter().map(|row| row.id).collect::<Vec<_>>(), [last, owner, shared]);
    assert_eq!(mb.default_account_row().map(|row| row.id), Some(owner));
    mb.account_mut(shared).unwrap().shared_of = Some(424_242);
    same(&mb, "its owner is gone");
    mb.accounts[2].id = owner;
    same(&mb, "one id twice");
}

/// A row says what the list said when it was made: the row of an account that is no shared mailbox
/// holds the account and nothing else of the mailbox.
#[test]
fn a_row_shows_its_account_alone() {
    let (mb, owner, _) = with_shared();
    let shown = format!("{:?}", mb.account_row(owner).unwrap());
    assert!(shown.contains("a@example.org") && !shown.contains("team@example.org"), "{shown}");
}

fn signed(provider: OAuthProvider, directory: Directory) -> Option<OAuth> {
    Some(OAuth { provider, directory, ..Default::default() })
}

fn work() -> Option<OAuth> {
    signed(OAuthProvider::Microsoft, Directory::Organisation)
}

/// The checks the table and the sweep below go through, by name.
type Check = (&'static str, fn(&AccountRow<'_>) -> bool);
const CHECKS: [Check; 13] = [
    ("calendar", |a| a.can_sync_calendar()),
    ("tasks", |a| a.can_sync_tasks()),
    ("contacts", |a| a.can_sync_contacts()),
    ("favorites", |a| a.can_fetch_favorites()),
    ("working_hours", |a| a.can_fetch_working_hours()),
    ("auto_replies", |a| a.can_set_auto_replies()),
    ("free_busy", |a| a.can_see_attendees_free_busy()),
    ("rules", |a| a.can_sync_rules()),
    ("categories", |a| a.can_sync_categories()),
    ("search", |a| a.can_search_mail_on_server()),
    ("shared_calendar", |a| a.can_open_shared_calendar()),
    ("shared_mailbox", |a| a.can_open_shared_mailbox()),
    ("switch_to_graph", |a| a.can_switch_to_graph()),
];

/// What an account that signs in with Microsoft can do, whatever keeps its mail, at a work or
/// school and at home alike.
const SIGNED_IN: [&str; 6] = ["calendar", "tasks", "contacts", "favorites", "working_hours", "auto_replies"];

/// The checks that say yes of the account `id`, in the order above.
fn can(mb: &Mailbox, id: Id) -> Vec<&'static str> {
    let row = mb.account_row(id).unwrap();
    CHECKS.iter().filter(|(_, check)| check(&row)).map(|(name, _)| *name).collect()
}

/// The checks that say yes of an account of `kind` signed in with `oauth`, alone in a mailbox.
fn alone(kind: AccountKind, oauth: Option<OAuth>) -> Vec<&'static str> {
    let mut mb = Mailbox::default();
    let id = mb.add_account(Account { oauth, ..account("ada@example.org", kind) });
    can(&mb, id)
}

const KINDS: [AccountKind; 7] = [
    AccountKind::Local,
    AccountKind::Imap,
    AccountKind::Microsoft,
    AccountKind::Jmap,
    AccountKind::Exchange,
    AccountKind::Zimbra,
    AccountKind::Unknown,
];

/// What an account can do, written out: an account that signs in with Microsoft, one of this
/// computer's too, has what Microsoft keeps beside the mail, and one whose mail goes through
/// Microsoft's server what it keeps for the mail too. Only one at a work or school sees other
/// people's calendars and when they are busy. No other account can do any of it, whatever sign-in
/// a file or a command gives it.
#[test]
fn each_account_can_do_what_the_table_says() {
    let with = |more: &[&'static str]| SIGNED_IN.iter().chain(more).copied().collect::<Vec<_>>();
    assert_eq!(alone(AccountKind::Imap, work()), with(&["free_busy", "shared_calendar", "switch_to_graph"]));
    assert_eq!(alone(AccountKind::Imap, signed(OAuthProvider::Microsoft, Directory::Personal)), with(&["switch_to_graph"]));
    assert_eq!(alone(AccountKind::Microsoft, work()), with(&["free_busy", "rules", "categories", "search", "shared_calendar", "shared_mailbox"]));
    assert_eq!(alone(AccountKind::Microsoft, signed(OAuthProvider::Microsoft, Directory::Personal)), with(&["rules", "categories", "search"]));
    assert_eq!(alone(AccountKind::Local, work()), with(&["free_busy", "shared_calendar"]));
    assert_eq!(alone(AccountKind::Local, signed(OAuthProvider::Microsoft, Directory::Personal)), with(&[]));
    let nothing: [&str; 0] = [];
    for kind in KINDS {
        assert_eq!(alone(kind, None), nothing, "{kind:?} with a password");
        assert_eq!(alone(kind, signed(OAuthProvider::Google, Directory::Unknown)), nothing, "{kind:?} signed in with Google");
        if !matches!(kind, AccountKind::Local | AccountKind::Imap | AccountKind::Microsoft) {
            assert_eq!(alone(kind, work()), nothing, "{kind:?} with a Microsoft sign-in");
        }
    }
}

/// A shared mailbox is read with the sign-in of the account it is opened through: its mail is
/// searched on its server, and nothing else is its own, while that account is here and can open
/// one.
#[test]
fn a_shared_mailbox_can_do_what_its_owner_lets_it() {
    let (mut mb, owner, shared) = with_shared();
    let nothing: [&str; 0] = [];
    assert_eq!(can(&mb, shared), nothing, "its owner has no sign-in");
    mb.account_mut(owner).unwrap().oauth = work();
    assert_eq!(can(&mb, shared), ["search"]);
    // A sign-in of its own, as a file may give it, changes nothing.
    mb.account_mut(shared).unwrap().oauth = work();
    assert_eq!(can(&mb, shared), ["search"]);
    mb.account_mut(owner).unwrap().oauth = signed(OAuthProvider::Microsoft, Directory::Personal);
    assert_eq!(can(&mb, shared), nothing, "a personal account opens none");
    mb.account_mut(owner).unwrap().oauth = work();
    mb.account_mut(owner).unwrap().kind = AccountKind::Imap;
    assert_eq!(can(&mb, shared), nothing, "an IMAP account opens none");
    mb.account_mut(owner).unwrap().kind = AccountKind::Microsoft;
    mb.account_mut(shared).unwrap().email = "not an address".into();
    assert_eq!(can(&mb, shared), nothing, "it has no address to read it by");
    mb.account_mut(shared).unwrap().email = "team@example.org".into();
    mb.account_mut(shared).unwrap().shared_of = Some(424_242);
    assert_eq!(can(&mb, shared), nothing, "its owner is gone");
    mb.account_mut(shared).unwrap().shared_of = Some(shared);
    assert_eq!(can(&mb, shared), nothing, "it names itself");
}

/// A shared mailbox's calendar is kept in step once one of its calendars is ticked, while the
/// account it is opened through is here and signs in with Microsoft.
#[test]
fn a_shared_mailboxs_calendar_is_kept_once_it_is_ticked() {
    let (mut mb, owner, shared) = with_shared();
    mb.account_mut(owner).unwrap().oauth = work();
    let calendar =
        |account, visible| Calendar { name: "Team".into(), visible, origin: Origin { account, ..Default::default() }, ..Default::default() };
    let kept = |mb: &Mailbox| mb.account_row(shared).unwrap().can_sync_calendar();
    assert!(!kept(&mb));
    mb.calendars.push(calendar(owner, true));
    assert!(!kept(&mb), "its owner's calendar is not its own");
    mb.calendars.push(calendar(shared, false));
    assert!(!kept(&mb), "not ticked");
    mb.calendars.push(calendar(shared, true));
    assert!(kept(&mb));
    mb.account_mut(owner).unwrap().oauth = None;
    assert!(!kept(&mb), "nobody signs in for it");
    mb.account_mut(owner).unwrap().oauth = work();
    mb.account_mut(shared).unwrap().shared_of = Some(424_242);
    assert!(!kept(&mb), "its owner is gone");
}

/// The checks that stand for one main has say what it says, for every account the window makes: of
/// each kind, with a password or the sign-in its kind takes, one of this computer's that kept a
/// Microsoft sign-in when its servers were cleared, and a shared mailbox.
#[test]
fn the_checks_say_what_mains_say_of_an_ordinary_account() {
    let mut mb = Mailbox::default();
    for (n, kind) in KINDS.into_iter().enumerate() {
        mb.add_account(account(&format!("plain{n}@example.org"), kind));
    }
    mb.add_account(Account { oauth: work(), ..account("imap@example.org", AccountKind::Imap) });
    mb.add_account(Account { oauth: work(), ..account("here@example.org", AccountKind::Local) });
    mb.add_account(Account { oauth: signed(OAuthProvider::Google, Directory::Unknown), ..account("g@example.org", AccountKind::Imap) });
    let owner = mb.add_account(Account { oauth: work(), ..account("work@example.org", AccountKind::Microsoft) });
    mb.add_account(Account { oauth: signed(OAuthProvider::Microsoft, Directory::Personal), ..account("home@example.org", AccountKind::Microsoft) });
    mb.add_shared_mailbox(owner, "team@example.org").unwrap();
    assert_eq!(mb.account_rows().len(), 13);
    for row in mb.account_rows() {
        let a = row.account();
        // (A Microsoft account with a password is not one MailCraft adds: main's rules check asks
        // no sign-in of it.)
        let ordinary = a.kind != AccountKind::Microsoft || a.is_shared() || a.oauth.is_some();
        assert_eq!(row.can_sync_tasks(), a.keeps_tasks(), "{}", a.email);
        // (An Exchange server account's contacts are kept through its server once one that can be
        // used is set, as its calendar is: none of these has one.)
        let through_server = a.kind == AccountKind::Exchange && a.ews.is_none();
        assert_eq!(row.can_sync_contacts(), a.keeps_contacts() && !through_server, "{}", a.email);
        assert_eq!(row.can_switch_to_graph(), a.on_imap_with_microsoft(), "{}", a.email);
        if ordinary {
            assert_eq!(row.can_sync_rules(), mb.keeps_rules(a.id), "{}", a.email);
        }
    }
}

/// No two checks contradict each other, whatever a file says of an account: every kind, with each
/// sign-in, alone or as a shared mailbox of an account that can or can't open one.
#[test]
fn no_two_checks_contradict_each_other() {
    let sign_ins = [
        None,
        work(),
        signed(OAuthProvider::Microsoft, Directory::Personal),
        signed(OAuthProvider::Microsoft, Directory::Unknown),
        signed(OAuthProvider::Google, Directory::Unknown),
    ];
    let mut seen = 0;
    for kind in KINDS {
        for oauth in &sign_ins {
            for owner_kind in [None, Some(AccountKind::Microsoft), Some(AccountKind::Imap)] {
                for ticked in [false, true] {
                    let mut mb = Mailbox::default();
                    let owner = owner_kind.map(|kind| mb.add_account(Account { oauth: work(), ..account("owner@example.org", kind) }));
                    let id = mb.add_account(Account { oauth: oauth.clone(), shared_of: owner, ..account("ada@example.org", kind) });
                    mb.calendars.push(Calendar { visible: ticked, origin: Origin { account: id, ..Default::default() }, ..Default::default() });
                    let yes = can(&mb, id);
                    let has = |name: &str| yes.contains(&name);
                    let when = format!("{kind:?} {oauth:?} owner {owner_kind:?} ticked {ticked}: {yes:?}");
                    // What Microsoft keeps beside the mail goes together.
                    let beside = SIGNED_IN.iter().skip(1).filter(|name| has(name)).count();
                    assert!(beside == 0 || beside == SIGNED_IN.len() - 1, "{when}");
                    assert!(beside == 0 || has("calendar"), "{when}");
                    // What it keeps for the mail too asks for both.
                    assert_eq!(has("rules"), has("categories"), "{when}");
                    assert!(!has("rules") || (has("tasks") && has("search")), "{when}");
                    // Opening other people's asks for a sign-in, and a shared mailbox for more.
                    // Their time is seen where their calendars can be opened.
                    assert!(!has("shared_calendar") || has("tasks"), "{when}");
                    assert_eq!(has("free_busy"), has("shared_calendar"), "{when}");
                    assert!(!has("shared_mailbox") || (has("shared_calendar") && has("rules")), "{when}");
                    // Mail is on Microsoft's server, or can switch to it: never both.
                    assert!(!(has("switch_to_graph") && has("search")), "{when}");
                    assert!(!has("switch_to_graph") || has("tasks"), "{when}");
                    // A shared mailbox has nothing of its own but its mail and a ticked calendar.
                    if owner.is_some() {
                        assert!(yes.iter().all(|name| ["search", "calendar"].contains(name)), "{when}");
                        assert!(!has("calendar") || (ticked && has("search")), "{when}");
                    }
                    seen += 1;
                }
            }
        }
    }
    assert_eq!(seen, 210);
}

/// The id of [`Mailbox::suitable_account`].
fn pick<'a>(mb: &'a Mailbox, preferred: Option<Id>, check: impl Fn(&AccountRow<'a>) -> bool) -> Option<Id> {
    mb.suitable_account(preferred, check).map(|row| row.id)
}

/// The account to do something with: the preferred one when it is suitable, else the first
/// suitable one down the folder pane, and none when none is.
#[test]
fn the_suitable_account_is_the_preferred_one_or_the_first_down_the_pane() {
    let mut mb = Mailbox::with_local_account("Ada Lovelace", "archive@example.org");
    let archive = mb.accounts[0].id;
    let imap = mb.add_account(Account { oauth: work(), ..account("imap@example.org", AccountKind::Imap) });
    let work_account = mb.add_account(Account { oauth: work(), ..account("work@example.org", AccountKind::Microsoft) });
    // The one in view has no calendar: the first down the pane that has.
    assert_eq!(pick(&mb, Some(archive), AccountRow::can_sync_calendar), Some(imap));
    assert_eq!(pick(&mb, None, AccountRow::can_sync_calendar), Some(imap));
    // The one in view has: it, though it isn't the first.
    assert_eq!(pick(&mb, Some(work_account), AccountRow::can_sync_calendar), Some(work_account));
    assert_eq!(pick(&mb, Some(imap), AccountRow::can_sync_rules), Some(work_account));
    // The owner's order decides, not the order they were added in.
    mb.move_account(work_account, Some(archive)).unwrap();
    assert_eq!(pick(&mb, Some(archive), AccountRow::can_sync_calendar), Some(work_account));
    // An account that isn't here is no preference, and none suitable is none.
    assert_eq!(pick(&mb, Some(424_242), AccountRow::can_sync_rules), Some(work_account));
    assert_eq!(pick(&mb, Some(archive), AccountRow::can_switch_to_graph), Some(imap));
    assert_eq!(pick(&mb, None, |_| false), None);
    assert_eq!(mb.suitable_account(None, AccountRow::is_default).map(|row| row.id), Some(archive));
    assert_eq!(Mailbox::default().suitable_account(Some(archive), |_| true).map(|row| row.id), None);
}

/// An online archive is shown under its account, not down the folder pane as an account of its
/// own: the rows leave it out, its id still gives its row, and it is suitable only when preferred.
#[test]
fn an_online_archive_has_a_row_but_isnt_down_the_pane() {
    let mut mb = Mailbox::default();
    let owner = mb.add_account(account("ada@example.org", AccountKind::Exchange));
    let archive = mb.add_archive(owner).unwrap();
    assert_eq!(mb.account_rows().iter().map(|row| row.id).collect::<Vec<_>>(), vec![owner]);
    assert!(mb.account_row(archive).is_some_and(|row| row.is_archive()));
    assert_eq!(pick(&mb, None, |row| row.id != owner), None);
    assert_eq!(pick(&mb, Some(archive), |_| true), Some(archive));
}

/// The checks of an account at `email` of `kind`, changed by `set`, alone in a mailbox.
fn alone_with(kind: AccountKind, set: impl FnOnce(&mut Account)) -> Vec<&'static str> {
    let mut a = account("ada@example.org", kind);
    set(&mut a);
    let mut mb = Mailbox::default();
    let id = mb.add_account(a);
    can(&mb, id)
}

/// A calendar server (CalDAV) with a calendar home, and one with only a contacts home.
fn calendar_server() -> Option<DavServer> {
    Some(DavServer { calendar_homes: vec!["https://dav.example.org/calendars/ada/".into()], ..Default::default() })
}
fn contacts_server() -> Option<DavServer> {
    Some(DavServer { contact_homes: vec!["https://dav.example.org/contacts/ada/".into()], ..Default::default() })
}

/// An account's calendar is kept in step whichever server keeps it: an Exchange server account's
/// through its server (#962), and one with a calendar server through that (#209). Nothing else
/// of Microsoft's comes with either.
#[test]
fn a_calendar_is_kept_whichever_server_keeps_it() {
    let ews = || Some(EwsServer { url: "https://mail.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    assert_eq!(alone_with(AccountKind::Exchange, |a| a.ews = ews()), ["calendar", "contacts"]);
    assert!(alone_with(AccountKind::Exchange, |_| {}).is_empty(), "no server set");
    assert!(alone_with(AccountKind::Exchange, |a| a.ews = Some(EwsServer::default())).is_empty(), "a server that can't be used");
    for kind in [AccountKind::Imap, AccountKind::Jmap, AccountKind::Exchange] {
        assert_eq!(alone_with(kind, |a| a.dav = calendar_server()), ["calendar"], "{kind:?}");
        assert!(alone_with(kind, |a| a.dav = contacts_server()).is_empty(), "{kind:?}: a contacts home has no calendar");
    }
    // Settings a file gives an account that may have none are never used.
    for kind in [AccountKind::Local, AccountKind::Microsoft, AccountKind::Zimbra, AccountKind::Unknown] {
        assert!(alone_with(kind, |a| a.dav = calendar_server()).is_empty(), "{kind:?}");
    }
    // An account that signs in with Microsoft keeps it so, a calendar server or not.
    assert_eq!(alone_with(AccountKind::Imap, |a| (a.oauth, a.dav) = (work(), calendar_server())), alone(AccountKind::Imap, work()));
    // Neither a shared mailbox nor an online archive has an Exchange server of its own.
    let mut mb = Mailbox::default();
    let owner = mb.add_account(Account { ews: ews(), ..account("ada@example.org", AccountKind::Exchange) });
    let archive = mb.add_archive(owner).unwrap();
    let shared = mb.add_account(Account { ews: ews(), shared_of: Some(owner), ..account("team@example.org", AccountKind::Exchange) });
    assert_eq!(can(&mb, owner), ["calendar", "contacts"]);
    assert!(can(&mb, archive).is_empty() && can(&mb, shared).is_empty());
    mb.account_mut(archive).unwrap().ews = ews();
    assert!(can(&mb, archive).is_empty(), "an online archive is read through its account's server");
    mb.account_mut(shared).unwrap().dav = calendar_server();
    assert!(can(&mb, shared).is_empty(), "a shared mailbox follows its owner's");
}

/// A JMAP account's contacts are kept in step with its server once the server has listed an
/// address book of it; before that it has nowhere to put a contact. An address book of an account
/// of another kind isn't enough, and a contacts server (CardDAV) isn't read yet.
#[test]
fn a_jmap_accounts_contacts_are_kept_once_it_has_an_address_book() {
    let mut mb = Mailbox::default();
    let jmap = mb.add_account(account("ada@example.org", AccountKind::Jmap));
    let other = mb.add_account(account("bea@example.org", AccountKind::Imap));
    assert!(!mb.account_row(jmap).unwrap().can_sync_contacts());
    assert!(mb.add_contact_folder(crate::contact_sync::ContactFolder { account: jmap, remote: "book-1".into(), ..Default::default() }).is_some());
    assert!(mb.account_row(jmap).unwrap().can_sync_contacts());
    assert!(mb.add_contact_folder(crate::contact_sync::ContactFolder { account: other, remote: "book-2".into(), ..Default::default() }).is_some());
    assert!(!mb.account_row(other).unwrap().can_sync_contacts());
    assert!(alone_with(AccountKind::Imap, |a| a.dav = contacts_server()).is_empty());
}

/// An account linked through GNOME Online Accounts doesn't sign in with Microsoft here, whatever
/// its file says: GNOME keeps its sign-in, and main reads nothing of it through Microsoft (its
/// rules, a shared mailbox under it, a Graph run).
#[test]
fn an_account_gnome_signs_in_for_does_nothing_through_microsoft() {
    let goa = || Some(GoaAccount { id: "account_1".into(), provider: "ms_graph".into() });
    for kind in [AccountKind::Imap, AccountKind::Microsoft] {
        assert!(alone_with(kind, |a| (a.oauth, a.goa) = (work(), goa())).is_empty(), "{kind:?}");
    }
    let mut mb = Mailbox::default();
    let id = mb.add_account(Account { oauth: work(), goa: goa(), ..account("ada@example.org", AccountKind::Microsoft) });
    assert_eq!(mb.account_row(id).unwrap().can_sync_rules(), mb.keeps_rules(id));
    assert!(mb.add_shared_mailbox(id, "team@example.org").is_err() && !mb.account_row(id).unwrap().can_open_shared_mailbox());
}
