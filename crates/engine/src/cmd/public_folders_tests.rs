// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Listing the public folders of an Exchange server account (#1263): the asking, its answer,
//! and the sign-in and server the listing belongs to.

use mailcraft_model::remote::{CalendarsDownload, ContactsDownload, EventsDownload, RemoteCalendar, RemoteEvent};
use mailcraft_model::sync::EwsDirectoryResult;
use mailcraft_model::{Account, PublicFolder, PublicFolderKind};
use serde_json::json;

use crate::Session;
use crate::cmd::ews_directory::Part;

fn session() -> (Session, u64) {
    let mut s = Session::empty();
    let added = s
        .run(
            "account.add",
            &json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap();
    (s, added["id"].as_u64().unwrap())
}

fn listing() -> Vec<PublicFolder> {
    vec![
        PublicFolder { id: "pf-holidays".into(), name: "Team / Holidays".into(), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-phones".into(), name: "Phone list".into(), kind: PublicFolderKind::Contacts },
    ]
}

/// A run's result for `account`: its own main calendar and contacts, and the browse answer `browsed` adds.
fn result(account: u64, browsed: Option<Vec<PublicFolder>>) -> EwsDirectoryResult {
    EwsDirectoryResult {
        account,
        email: "ada@example.org".into(),
        calendars: Some(CalendarsDownload {
            account,
            email: "ada@example.org".into(),
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        }),
        contacts: vec![ContactsDownload { account, email: "ada@example.org".into(), complete: true, ..Default::default() }],
        public_browsed: browsed.is_some(),
        public_listing: browsed,
        ..Default::default()
    }
}

/// Takes in a browse answer the way a run's comes in: the listing rides with the number of the
/// browse the session is waiting for (#1270 review round 29).
fn apply_browse(s: &mut Session, mut browse: EwsDirectoryResult) {
    browse.public_browse_token = s.public_folders.get(&browse.account).map_or(0, |listing| listing.browse_token);
    crate::cmd::ews_directory::apply_ews_directory(s, &browse).unwrap();
}

/// A run's answer with one appointment downloaded onto the account's own calendar, beside a
/// browse that hasn't come: what a refused undo of the account's addition reaches (#1270 review).
fn appointment_run(account: u64) -> EwsDirectoryResult {
    let mut r = result(account, None);
    r.events = vec![EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "own-main".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-own".into(), title: "Standup".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    }];
    r
}

/// The appointment of `appointment_run`, as it stands in the mailbox.
fn downloaded_appointment(s: &Session, account: u64) -> mailcraft_model::Id {
    s.mailbox.events.values().find(|e| e.origin.account == account && e.origin.id == "ev-own").expect("the appointment came down").id
}

#[test]
fn a_listing_is_asked_for_by_the_next_run_and_answered_when_it_comes() {
    let (mut s, account) = session();
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert!(!request.browse_public && request.browse_token == 0);
    let asked = s.run("publicFolders.list", &json!({"account": account})).unwrap();
    assert_eq!(asked["pending"], true);
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert!(request.browse_public);
    let waiting = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((waiting["pending"].clone(), waiting["listed"].clone()), (json!(true), json!(false)));
    // A run that wasn't asked for it (started before) leaves the asking as it was.
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None)).unwrap();
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["pending"], true);
    apply_browse(&mut s, result(account, Some(listing())));
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["pending"], false);
    assert_eq!(listed["folders"][0], json!({"id": "pf-holidays", "name": "Team / Holidays", "kind": "calendar"}));
    assert_eq!(listed["folders"][1]["kind"], "contacts");
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert!(!request.browse_public, "a listing is made once for each asking");
    // Nothing of the listing is in the mailbox file.
    assert!(!serde_json::to_string(&s.mailbox).unwrap().contains("pf-holidays"));
}

/// A browse's listing settles the browse whose number it carries, and no other: an answer that
/// belongs to an earlier browse — another mailbox's, or one's own before a second asking — is a
/// stranger's word, while the browse keeps waiting (#1270 review round 29).
#[test]
fn a_browse_answer_only_settles_the_browse_it_carries_the_number_of() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert!(request.browse_public && request.browse_token != 0, "the run carries the browse's number: {:?}", request.browse_token);
    // A call that finds the browse on its way joins that browse: the same number on the next run.
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let joined = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert_eq!(joined.browse_token, request.browse_token, "the second call joins the browse on its way");
    // An answer bearing another browse's number passes by: the browse waits, and nothing of
    // that listing shows.
    let mut stranger = result(account, Some(listing()));
    stranger.public_browse_token = request.browse_token + 1;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &stranger).unwrap();
    let waiting = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((waiting["pending"].clone(), waiting["listed"].clone()), (json!(true), json!(false)), "a stranger's listing is not taken in");
    // The browse's own number settles it.
    let mut own = result(account, Some(listing()));
    own.public_browse_token = request.browse_token;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &own).unwrap();
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((listed["pending"].clone(), listed["listed"].clone()), (json!(false), json!(true)));
    // A second browse takes a new number, and an echo of the first answer settles nothing of it.
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let second = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert_ne!(second.browse_token, request.browse_token, "every browse its own number");
    let mut echo = result(account, Some(listing()));
    echo.public_browse_token = request.browse_token;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &echo).unwrap();
    assert_eq!(
        s.run("publicFolders.listed", &json!({"account": account})).unwrap()["pending"],
        true,
        "the first browse's answer is not the second's"
    );
}

#[test]
fn a_listing_that_couldnt_be_made_says_so() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut failed = result(account, None);
    failed.public_browsed = true;
    failed.errors.push("Couldn't list the public folders".into());
    apply_browse(&mut s, failed);
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((listed["pending"].clone(), listed["failed"].clone(), listed["listed"].clone()), (json!(false), json!(true), json!(false)));
}

#[test]
fn public_folders_are_for_an_exchange_server_accounts_own_mailbox_only() {
    let mut s = Session::empty();
    assert!(s.run("publicFolders.list", &json!({})).is_err());
    let id = s.run("account.add", &json!({"email": "ada@example.org"})).unwrap()["id"].as_u64().unwrap();
    assert!(s.run("publicFolders.list", &json!({"account": id})).is_err());
}

#[test]
fn the_default_account_for_a_browse_skips_one_whose_server_cannot_be_used() {
    // (An Exchange account loaded without usable server settings: the run answering a browse is
    // built from those settings, so such an account must not be the default a listing hangs on
    // waiting for an answer that can never come (#1365 review).)
    let (mut s, account) = session();
    s.mailbox.accounts.insert(
        0,
        Account {
            id: 999,
            name: "Bare".into(),
            email: "bare@example.org".into(),
            kind: mailcraft_model::AccountKind::Exchange,
            ..Default::default()
        },
    );
    let answer = s.run("publicFolders.list", &json!({})).unwrap();
    assert_eq!(answer["account"].as_u64(), Some(account), "the browse goes to the account that can answer it");
}

#[test]
fn changing_the_address_is_a_server_change_when_the_sign_in_is_the_address() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    // (The server names no user name, so the address is the sign-in: changing it signs in
    // somewhere else in the owner's name (#1365 review).)
    s.run("account.edit", &json!({"id": account, "email": "ada.two@example.org"})).unwrap();
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"], false, "a changed address signs in elsewhere");
    // (While a user name is named, the address alone changes no sign-in, but what is asked.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut again = result(account, Some(listing()));
    again.email = "ada.two@example.org".into();
    again.username = "EXAMPLE\\ada".into();
    if let Some(list) = &mut again.calendars {
        list.email = "ada.two@example.org".into();
    }
    for book in &mut again.contacts {
        book.email = "ada.two@example.org".into();
    }
    apply_browse(&mut s, again);
    s.run("account.edit", &json!({"id": account, "email": "ada.three@example.org"})).unwrap();
    assert!(!s.public_folders.contains_key(&account), "where the folders are is asked for the address, so another one is asked anew");
    // (So too with a listing still asked for: what the owner said yes to named the other address.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    assert!(crate::cmd::ews_directory::ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().browse_public);
    s.run("account.edit", &json!({"id": account, "email": "ADA.three@example.org"})).unwrap();
    assert!(s.public_folders.contains_key(&account), "spelled otherwise it is the same address");
    s.run("account.edit", &json!({"id": account, "email": "ada.four@example.org"})).unwrap();
    assert!(!crate::cmd::ews_directory::ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().browse_public);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().email.to_lowercase(), "ada.three@example.org");
    assert!(!s.public_folders.contains_key(&account), "nor does it go over to the address an undo puts back");
}

#[test]
fn a_cut_public_listing_says_it_did_not_reach_every_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (A tree too wide for one walk: the listing is honest about the folders it left.)
    let mut cut = result(account, Some(listing()));
    cut.public_partial = true;
    apply_browse(&mut s, cut);
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["truncated"], true);
    assert_eq!(listed["listed"], true);
    // (A walk that gets through takes the notice back.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["truncated"], false);
}

#[test]
fn the_same_sign_in_spelled_otherwise_keeps_the_public_folders() {
    let (mut s, account) = session();
    let listed = |s: &mut Session| s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"].clone();
    // (Address sign-in: no user name, the account's address signs in.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    // (The server takes its sign-in however it is spelled, and a user name filled in with the
    // account's own address is the address sign-in (#1270 review).)
    s.run("account.edit", &json!({"id": account, "email": "ADA@Example.ORG"})).unwrap();
    assert_eq!(listed(&mut s), json!(true), "another spelling is the same sign-in");
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "ada@example.org"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(true), "a user name of the account's own address is the address sign-in");
    // (A named sign-in is a new one: the listing goes, and comes back with a fresh browse.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(false), "a named sign-in is another one");
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut listed_run = result(account, Some(listing()));
    listed_run.username = "EXAMPLE\\ada".into();
    apply_browse(&mut s, listed_run);
    assert_eq!(listed(&mut s), json!(true), "the new sign-in's browse answered");
    // (A case-only change of the named sign-in is nobody's new sign-in.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "example\\ADA"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(true), "the listing stands through a case-only edit");
    // (A different sign-in still clears.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\bob"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(false), "a genuinely different sign-in clears the listing");
}

/// A named sign-in changed only in the case of a letter beyond ASCII is the same sign-in: the
/// edit guard folds Unicode case, and the public-folder identity and the result check fold the
/// same way — the listing and the shown folders stand through the edit (#1270 review round 26).
#[test]
fn a_case_only_change_beyond_ascii_keeps_the_public_folders() {
    let (mut s, account) = session();
    let ews = |name: &str| json!({"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": name});
    s.run("account.edit", &json!({"id": account, "ews": ews("EXAMPLE\\Élodie")})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut listed = result(account, Some(listing()));
    listed.username = "EXAMPLE\\Élodie".into();
    apply_browse(&mut s, listed);
    // (The very same name, spelled with the lower-case letter the guard folds to.)
    s.run("account.edit", &json!({"id": account, "ews": ews("example\\élodie")})).unwrap();
    let after = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(after["listed"], true, "the edit guard and the identity agree on one sign-in");
    assert_eq!(after["folders"].as_array().map_or(0, |f| f.len()), 2, "the listing stands through a case-only edit");
    // (A genuinely different name — beyond the case fold — still clears.)
    s.run("account.edit", &json!({"id": account, "ews": ews("example\\élodie2")})).unwrap();
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"], false);
}

#[test]
fn undoing_the_server_edit_forgets_the_other_server_s_public_folders() {
    let (mut s, account) = session();
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://other.example.org/EWS/Exchange.asmx", "username": ""}})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"], true, "the other server listed its folders");
    // (The step back over the edit that moved the account: the folders listed on the other
    // server don't stay under the old one (#1365 review).)
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"], false);
    assert!(!s.public_folders.contains_key(&account), "no listing of the other server stands under this account");
}

/// Undoing the addition of an account takes its pending browse with it: the redo brings the
/// same account and server back, and an old request standing in the session would have the next
/// full send and receive walk the folder tree without the owner having asked again (#1270
/// review).
#[test]
fn an_undone_account_takes_its_pending_browse_with_it() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    assert!(s.public_folders.contains_key(&account), "the browse waits for the next run");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(!s.public_folders.contains_key(&account), "an account the step took away leaves no browse behind");
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(s.mailbox.account(account).map(|a| a.email.as_str()), Some("ada@example.org"), "the redo brings the account back");
    assert!(!s.public_folders.contains_key(&account), "and it browses only when the owner asks again");
}

#[test]
fn a_user_name_of_only_blanks_signs_in_with_the_address() {
    let (mut s, account) = session();
    let listed = |s: &mut Session| s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"].clone();
    // (A mailbox that carries a user name of blanks — the server names nobody, so the address
    // signs in, as if the field were empty (#1270 review).)
    s.mailbox.account_mut(account).unwrap().ews.as_mut().unwrap().username = "  ".to_owned();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": ""}})).unwrap();
    assert_eq!(listed(&mut s), json!(true), "blanks are the empty name");
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "ada@example.org"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(true), "the account's own address as user name is the address sign-in");
    // (A named sign-in is another one.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    assert_eq!(listed(&mut s), json!(false));
}

#[test]
fn an_online_archive_shows_no_public_folders() {
    let (mut s, account) = session();
    let mut archive = s.mailbox.account(account).unwrap().clone();
    archive.id = 999;
    archive.email = "ada-archive@example.org".to_owned();
    archive.archive_of = Some(account);
    s.mailbox.accounts.push(archive.clone());
    // (Its runs carry no directory part: a listing asked for there could never come, so the
    // archive is not offered and not taken (#1365 review).)
    assert!(archive.is_archive());
    assert!(!crate::cmd::public_folders::eligible(&archive));
    assert!(s.run("publicFolders.listed", &json!({"account": 999})).is_err());
    assert!(s.run("publicFolders.list", &json!({"account": 999})).is_err());
}

/// The yes to a listing question stands on the account its browse resolves to and the server
/// that account signs in at: an EWS address moved while the question waits is another question
/// (#1270 review).
#[test]
fn a_listing_question_beyond_a_server_change_is_another_question() {
    let (mut s, account) = session();
    let params = json!({"account": account});
    let what = crate::agent::describe(&s, "publicFolders.list", &params);
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.list", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.list", &params).is_ok(), "unchanged");
    // (The ids a browse brings belong to the server it walked: the yes was asked of that one.)
    s.mailbox.account_mut(account).unwrap().ews =
        Some(mailcraft_model::EwsServer { url: "https://other.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    let refused = shown.check(&s, "publicFolders.list", &params).err().unwrap();
    assert!(refused.contains("has changed"), "{refused}");
}

/// A listing question that came to its account by the fallback is bound to that account: when
/// it steps out of the Exchange list while the question waits, the answer would browse another
/// account's folders — another question (#1270 review).
#[test]
fn a_fallback_listing_question_follows_no_account_that_came_ineligible() {
    let (mut s, account) = session();
    let added = s
        .run("account.add", &json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://second.example.org/EWS/Exchange.asmx"}}))
        .unwrap();
    let other = added["id"].as_u64().unwrap();
    let params = json!({});
    let what = crate::agent::describe(&s, "publicFolders.list", &params);
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.list", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.list", &params).is_ok(), "unchanged");
    assert_eq!(crate::cmd::public_folders::account_of(&s, &params).ok(), Some(account), "the fallback names the first eligible");
    s.mailbox.account_mut(account).unwrap().ews = None;
    assert_eq!(crate::cmd::public_folders::account_of(&s, &params).ok(), Some(other), "the browse would move to the second account");
    let refused = shown.check(&s, "publicFolders.list", &params).err().unwrap();
    assert!(refused.contains("has changed"), "{refused}");
}

/// No question is put up for a listing no eligible account can serve: the command itself
/// errors, so a yes could never be held to a browse (#1270 review).
#[test]
fn no_listing_question_without_an_eligible_account() {
    let (s, _account) = session();
    let params = json!({"account": 999});
    let what = crate::agent::describe(&s, "publicFolders.list", &params);
    assert!(crate::agent::bind::Shown::new(&s, "publicFolders.list", &params, &what).is_none());
}

/// The browse is left pending: undoing the account's addition takes the account the listing was
/// asked for along, and the swap already cut its listing — the refused undo must hand both back
/// and leave the browse pending; the owner's own undo takes them for good (#1270 review).
#[test]
fn a_refused_undo_keeps_the_asked_for_listing() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (A downloaded appointment of that account, and the owner is changing it: the undo of the
    // account addition reaches it, so the agent's undo fails there — after the swap cut the
    // account and its listing.)
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &appointment_run(account)).unwrap();
    let event = downloaded_appointment(&s, account);
    s.owner_changing = vec![event];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    let refused = s.run("edit.undo", &json!({}));
    s.agent = None;
    s.owner_changing = Vec::new();
    assert!(refused.unwrap_err().to_string().contains("the owner is changing in the window"));
    assert!(s.mailbox.account(account).is_some(), "the restored mailbox keeps the account");
    assert!(s.public_folders.contains_key(&account), "the refused undo leaves the asked-for browse as it was");
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["pending"], true, "still pending after the refused undo");
    // (The owner's own undo is another matter: the account goes back, and a browse of an
    // account that no longer stands has nothing to stand under.)
    assert!(s.undo());
    assert!(s.mailbox.account(account).is_none(), "the owner's undo takes the account back");
    assert!(!s.public_folders.contains_key(&account), "and the asked-for browse with it");
}

/// An agent's account removal cuts the account's listing and pending browse as it goes, and the
/// post-execution refusal — an appointment of the account the owner is changing — must hand
/// both back; a removal that stands takes them with it for good (#1270 review).
#[test]
fn a_refused_removal_keeps_the_public_listing() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &appointment_run(account)).unwrap();
    let event = downloaded_appointment(&s, account);
    s.owner_changing = vec![event];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    let refused = s.run("account.remove", &json!({"id": account}));
    s.agent = None;
    s.owner_changing = Vec::new();
    assert!(refused.unwrap_err().to_string().contains("the owner is changing in the window"));
    assert!(s.mailbox.account(account).is_some(), "the restored mailbox keeps the account");
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["listed"], true, "the refused removal hands the cached listing back");
    assert_eq!(listed["folders"].as_array().map_or(0, |f| f.len()), 2, "whole: {:?}", listed["folders"]);
    // (The owner's own removal is none of this: it stands, and the listing goes with the account.)
    s.run("account.remove", &json!({"id": account})).unwrap();
    assert!(!s.public_folders.contains_key(&account), "a removal that stands takes the listing with it");
}

#[test]
fn a_removed_account_leaves_no_listing_behind() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    assert!(s.public_folders.contains_key(&account));
    s.run("account.remove", &json!({"id": account})).unwrap();
    assert!(!s.public_folders.contains_key(&account));
}

#[test]
fn a_reload_that_makes_the_account_ineligible_drops_the_asked_for_listing() {
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut other = s.mailbox.clone();
    other.account_mut(account).unwrap().ews.as_mut().unwrap().url = "http://exchange.example.org/EWS/Exchange.asmx".into();
    assert!(!crate::cmd::public_folders::eligible(other.account(account).unwrap()));
    let mut archive = s.mailbox.clone();
    archive.account_mut(account).unwrap().archive_of = Some(999);
    let path = s.path.clone();
    s.replace_mailbox(archive, path);
    assert!(!s.public_folders.contains_key(&account));
}

/// A browse result that arrives where no browse was asked for — after another mailbox was opened
/// under the same account number, address and server — makes no listing there; a result that
/// settles the browse the session is waiting on still does (#1270 review).
#[test]
fn a_browse_result_nobody_asked_for_makes_no_listing() {
    let (mut s, account) = session();
    // (Nothing asked in this mailbox: the result belongs to an earlier opening.)
    apply_browse(&mut s, result(account, Some(listing())));
    assert!(s.public_folders.get(&account).is_none_or(|l| l.folders.is_none()), "no listing from a browse nobody asked for");
    // (The browse this opening asked for settles as ever.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    assert_eq!(s.public_folders.get(&account).and_then(|l| l.folders.as_ref()).map(Vec::len), Some(2), "the pending browse settles");
    assert!(!s.public_folders[&account].asked, "and is no longer pending");
}

/// The listing question names the account whose sign-in will browse: with no account in the
/// params the command takes the first eligible one, and the approval says the same (#1270
/// review).
#[test]
fn the_listing_approval_names_the_account_it_would_browse() {
    let (mut s, account) = session();
    s.run("account.add", &json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://second.example.org/EWS/Exchange.asmx"}}))
        .unwrap();
    let params = json!({});
    assert_eq!(crate::cmd::public_folders::account_of(&s, &params).ok(), Some(account));
    let what = crate::agent::describe(&s, "publicFolders.list", &params);
    let email = s.mailbox.account(account).unwrap().email.clone();
    assert!(what.contains(&email), "{what} names the account the browse would use");
}

/// A reload of the same file that changes one account must not lose the listings of the
/// accounts it leaves alone: a listing belongs to the account it was read with, and the
/// untouched account still connects where its listing was read. Only the changed account's
/// listing goes — the file no longer connects where that one was read (#1270 review).
#[test]
fn a_reload_keeps_the_unchanged_account_s_listing_and_drops_the_changed_one() {
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.id = 77;
    twin.email = "twin@example.org".into();
    twin.ews.as_mut().unwrap().url = "https://twin.example.org/EWS/Exchange.asmx".into();
    s.mailbox.accounts.push(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    s.run("publicFolders.list", &json!({"account": 77})).unwrap();
    assert!(s.public_folders.contains_key(&account) && s.public_folders.contains_key(&77), "{:?}", s.public_folders.keys().collect::<Vec<_>>());
    let mut changed = s.mailbox.clone();
    changed.account_mut(77).unwrap().ews.as_mut().unwrap().url = "https://elsewhere.example.org/EWS/Exchange.asmx".into();
    let path = s.path.clone();
    s.replace_mailbox(changed, path);
    assert!(s.public_folders.contains_key(&account), "the untouched account still connects where its listing was read");
    assert!(!s.public_folders.contains_key(&77), "the changed account's listing went with its old server");
}

/// The file read back may write the account's address in another case: it is the same account
/// still, as `account.edit` has it, and its listing stands (#3287 review).
#[test]
fn a_reload_with_the_address_in_another_case_keeps_the_listing() {
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut recased = s.mailbox.clone();
    let email = &mut recased.account_mut(account).unwrap().email;
    *email = email.to_uppercase();
    let path = s.path.clone();
    s.replace_mailbox(recased, path);
    assert!(s.public_folders.contains_key(&account), "the same account, whatever the case of its address");
}

/// A file.open refused part-way back brings the mailbox from the run's snapshot — and with it
/// the public listing the swap had set aside: the refusal says nothing happened, and the
/// listing was read by the accounts that stand again (#1270 review).
#[test]
fn a_refused_file_open_leaves_the_public_listing_standing() {
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing())));
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &appointment_run(account)).unwrap();
    let event = downloaded_appointment(&s, account);
    // The file to open lacks the appointment: bringing its mailbox would take the owner's
    // held event away.
    let mut without = s.mailbox.clone();
    let _ = without.remove_event(event);
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&without).unwrap());
    s.owner_changing = vec![event];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    let refused = s.run("file.open", &json!({"name": "older.mailcraft", "data": data}));
    assert!(refused.is_err(), "the owner's held event refuses the swap");
    assert!(s.public_folders.get(&account).is_some_and(|l| l.folders.is_some()), "the listing stands with the mailbox the refusal brings back");
    assert!(s.mailbox.events.values().any(|e| e.id == event), "and the appointment stands too");
}

/// A refused replacement restores both the opening and the kept-listing marker. The discarded
/// replacement must not leave a marker that a later deferred browse could mistake for its own.
#[test]
fn a_refused_file_open_restores_the_kept_listing_marker() {
    use mailcraft_model::Contact;
    let (mut s, _) = session();
    s.path = Some("mailbox.mailcraft".into());
    let same = s.mailbox.clone();
    let path = s.path.clone();
    s.replace_mailbox(same, path);
    let kept = s.kept_listing_reload.clone();
    assert!(kept.is_some());
    let contact = s.mailbox.add_contact(Contact::default());
    let mut without = s.mailbox.clone();
    let _ = without.remove_contact(contact);
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&without).unwrap());
    s.owner_changing = vec![contact];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    assert!(s.run("file.open", &json!({"name": "older.mailcraft", "data": data})).is_err());
    assert_eq!(s.kept_listing_reload, kept, "the discarded replacement's marker survived");
}

/// `file.open` with `data` clears the file the mailbox saves back to, and a refusal brings the
/// mailbox back — path and all: the owner's later edits must still reach the file the mailbox
/// was opened from, not start a fresh unsaved one (#1270 review round 22).
#[test]
fn a_refused_file_open_keeps_the_file_the_mailbox_saves_back_to() {
    let (mut s, _) = session();
    s.path = Some("mailbox.mailcraft".into());
    let contact = s.mailbox.add_contact(mailcraft_model::Contact::default());
    // The file to open lacks the contact: bringing its mailbox would take the owner's held
    // one away.
    let mut without = s.mailbox.clone();
    let _ = without.remove_contact(contact);
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&without).unwrap());
    s.owner_changing = vec![contact];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    assert!(s.run("file.open", &json!({"name": "older.mailcraft", "data": data})).is_err(), "the owner's held contact refuses the swap");
    assert_eq!(s.path.as_deref(), Some(std::path::Path::new("mailbox.mailcraft")), "the refused open leaves the save path where it was");
}

/// The mailbox swap clears the dirty flag with the mailbox; a refusal brings the old mailbox
/// back with its unsaved changes, and they have to stay marked unsaved — else the host believes
/// the file holds them and a later server cleanup could drop what was never written
/// (#1270 review round 23).
#[test]
fn a_refused_file_open_keeps_unsaved_changes_marked_unsaved() {
    let (mut s, _) = session();
    s.path = Some("mailbox.mailcraft".into());
    let contact = s.mailbox.add_contact(mailcraft_model::Contact::default());
    let mut without = s.mailbox.clone();
    let _ = without.remove_contact(contact);
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&without).unwrap());
    s.dirty = true;
    s.owner_changing = vec![contact];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    assert!(!s.file_is_current(), "the held changes leave the file behind");
    assert!(s.run("file.open", &json!({"name": "older.mailcraft", "data": data})).is_err(), "the owner's held contact refuses the swap");
    assert!(!s.file_is_current(), "the restored mailbox still says its changes are unsaved");
    assert!(s.dirty, "and the flag itself goes back with the mailbox");
}

/// The take-in keeps the labels the run told apart: the deep pair whose cut labels matched
/// arrives marked, shows under those marks, and opens by id though the names differ only in
/// the mark (#1270 review round 19 follow-up).
#[test]
fn the_applied_listing_shows_the_labels_the_run_told_apart() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let marked = |mark: &str| format!("{}… / Operations / Holidays #{mark}", "x".repeat(196));
    let rows = vec![
        PublicFolder { id: "pf-a".into(), name: marked("00000001"), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-b".into(), name: marked("00000002"), kind: PublicFolderKind::Calendar },
    ];
    apply_browse(&mut s, result(account, Some(rows)));
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["folders"][0]["name"], marked("00000001"), "{listed}");
    assert_eq!(listed["folders"][1]["name"], marked("00000002"), "{listed}");
}

/// Two eligible accounts, one address, one server, and display names that part only past the
/// clip: the ask shows the clipped name alone, so the account id has to tell them apart too —
/// a yes to this ask belongs to one sign-in (#1270 review round 21).
#[test]
fn accounts_whose_names_only_part_past_the_clip_are_told_apart_in_the_ask() {
    let (mut s, account) = session();
    let head = "Shared name ".repeat(5);
    s.mailbox.account_mut(account).unwrap().display_name = format!("{head} A");
    s.mailbox.accounts.push(Account {
        id: 777,
        email: "ada@example.org".into(),
        kind: mailcraft_model::AccountKind::Exchange,
        display_name: format!("{head} B"),
        ews: Some(mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() }),
        ..Default::default()
    });
    let ask = crate::agent::describe(&s, "publicFolders.list", &json!({"account": account}));
    assert!(ask.contains(&format!("account {account}")), "the clipped names read alike, so the ask must name the id: {ask}");
}

/// A same-file reload that keeps a pending browse must keep the queued turn that browse waits
/// on: the reload clears the round's line, and the retry after the opening number changed can
/// only requeue accounts a run had already carried (#1270 review round 40).
#[test]
fn a_same_file_reload_keeps_the_queued_turn_of_a_pending_browse() {
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (Waiting its turn behind the other account, as the round left it.)
    s.driver.round.queue.push_back((99, false));
    s.driver.round.queue.push_back((account, false));
    assert!(s.public_folders.get(&account).is_some_and(|l| l.asked), "the browse is pending");
    let same = s.mailbox.clone();
    let path = s.path.clone();
    s.replace_mailbox(same, path);
    assert!(s.public_folders.get(&account).is_some_and(|l| l.asked), "the reload kept the pending listing");
    assert!(s.driver.round.is_queued(account), "and the turn that browse waits on: {:?}", s.driver.round.queue);
}

/// A refused File Open brings the queued turn back with the listing and the openings number:
/// a browse that hadn't started can't be helped by the openings restore alone, and without its
/// turn the listing would wait for a round that never calls it. A swap that goes through of
/// another file still drops the old line (#1270 review round 40).
#[test]
fn a_refused_file_open_keeps_the_queued_turn_and_a_successful_one_does_not() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    s.path = Some("mailbox.mailcraft".into());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    s.driver.round.queue.push_back((account, false));
    let contact = s.mailbox.add_contact(Contact::default());
    let mut without = s.mailbox.clone();
    let _ = without.remove_contact(contact);
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&without).unwrap());
    s.owner_changing = vec![contact];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    assert!(s.run("file.open", &json!({"name": "older.mailcraft", "data": data.clone()})).is_err(), "the owner's held contact refuses the swap");
    assert!(s.driver.round.is_queued(account), "the refused swap leaves the waiting turn: {:?}", s.driver.round.queue);
    // (A swap that goes through to another file: the old line was the old mailbox's.)
    s.owner_changing = Vec::new();
    s.run("file.open", &json!({"name": "older.mailcraft", "data": data})).unwrap();
    assert!(!s.driver.round.is_queued(account), "the mailbox that came in starts its own line: {:?}", s.driver.round.queue);
}

/// The same for a refused account removal: it puts the listings aside and clears the driver
/// before the step can still be refused, and the refusal says nothing was changed — the
/// account stands again with its waiting turn (#1270 review round 40).
#[test]
fn a_refused_account_remove_keeps_the_queued_turn() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    s.driver.round.queue.push_back((account, false));
    let held =
        s.mailbox.add_contact(Contact { origin: mailcraft_model::Origin { account, id: "c-1".into(), ..Default::default() }, ..Default::default() });
    s.owner_changing = vec![held];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    // (And what a run under way signed in with, before another password was typed.)
    let round = crate::sync_driver::sign_in::SignInFor::Round;
    s.sign_in_begins(account, round);
    s.password_typed(account, false);
    assert!(s.run("account.remove", &json!({"id": account})).is_err(), "the owner's held card refuses the removal");
    assert!(!s.still_so(account, round, false), "that run's answer is still about the older password");
    assert!(s.driver.round.is_queued(account), "the refused removal leaves the waiting turn: {:?}", s.driver.round.queue);
}
