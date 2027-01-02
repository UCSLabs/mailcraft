// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Picking calendars and address books of the public folders (#1263).

use mailcraft_model::contact_sync::{FolderOwner, RemoteContactFolder};
use mailcraft_model::remote::{CalendarsDownload, ContactsDownload, EventsDownload, RemoteCalendar, RemoteContact, RemoteEvent};
use mailcraft_model::sync::EwsDirectoryResult;
use mailcraft_model::{Account, Calendar, Origin, PublicFolder, PublicFolderKind, Rights};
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

/// A public address book on the account's list as a file saved it: `publicFolders.open` can pick
/// one, and a pick a file holds stays as it is.
fn keep_book_pick(s: &mut Session, account: u64, id: &str) {
    let name = s
        .public_folders
        .get(&account)
        .and_then(|l| l.folders.as_ref())
        .and_then(|f| f.iter().find(|f| f.id == id))
        .map_or_else(|| id.to_owned(), |f| f.name.clone());
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder { id: id.into(), name, kind: PublicFolderKind::Contacts });
}

/// A run's result for `account`: its own main calendar and contacts, and what `public` adds.
fn result(account: u64, browsed: Option<Vec<PublicFolder>>, public: bool) -> EwsDirectoryResult {
    let mut calendars = vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }];
    let mut events = Vec::new();
    // The account's own contacts, of its main folder; the public book comes beside it.
    let mut contacts = vec![ContactsDownload { account, email: "ada@example.org".into(), complete: true, ..Default::default() }];
    if public {
        calendars.push(RemoteCalendar {
            id: "pf-holidays".into(),
            name: "Team / Holidays".into(),
            group: "Public Folders".into(),
            rights: Rights::Read,
            ..Default::default()
        });
        events.push(EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            group: "Public Folders".into(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent {
                id: "ev-1".into(),
                title: "Summer break".into(),
                start: 1_782_892_800,
                end: 1_782_896_400,
                ..Default::default()
            }],
            ..Default::default()
        });
        contacts.push(ContactsDownload {
            account,
            email: "ada@example.org".into(),
            complete: true,
            contacts: vec![RemoteContact { id: "c-1".into(), display_name: "Front desk".into(), ..Default::default() }],
            folder: Some(RemoteContactFolder {
                id: "pf-phones".into(),
                name: "Phone list".into(),
                owner: FolderOwner::Public,
                writable: false,
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    EwsDirectoryResult {
        account,
        email: "ada@example.org".into(),
        calendars: Some(CalendarsDownload { account, email: "ada@example.org".into(), complete: true, calendars, ..Default::default() }),
        events,
        contacts,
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
    let mut r = result(account, None, false);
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
    assert!(!request.browse_public && request.public.is_empty());
    let asked = s.run("publicFolders.list", &json!({"account": account})).unwrap();
    assert_eq!(asked["pending"], true);
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert!(request.browse_public);
    let waiting = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((waiting["pending"].clone(), waiting["listed"].clone()), (json!(true), json!(false)));
    // A run that wasn't asked for it (started before) leaves the asking as it was.
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, false)).unwrap();
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["pending"], true);
    apply_browse(&mut s, result(account, Some(listing()), false));
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["pending"], false);
    assert_eq!(listed["folders"][0], json!({"id": "pf-holidays", "name": "Team / Holidays", "kind": "calendar", "open": false}));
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
    let mut stranger = result(account, Some(listing()), false);
    stranger.public_browse_token = request.browse_token + 1;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &stranger).unwrap();
    let waiting = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((waiting["pending"].clone(), waiting["listed"].clone()), (json!(true), json!(false)), "a stranger's listing is not taken in");
    // The browse's own number settles it.
    let mut own = result(account, Some(listing()), false);
    own.public_browse_token = request.browse_token;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &own).unwrap();
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((listed["pending"].clone(), listed["listed"].clone()), (json!(false), json!(true)));
    // A second browse takes a new number, and an echo of the first answer settles nothing of it.
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let second = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert_ne!(second.browse_token, request.browse_token, "every browse its own number");
    let mut echo = result(account, Some(listing()), false);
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
    let mut failed = result(account, None, false);
    failed.public_browsed = true;
    failed.errors.push("Couldn't list the public folders".into());
    apply_browse(&mut s, failed);
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!((listed["pending"].clone(), listed["failed"].clone(), listed["listed"].clone()), (json!(false), json!(true), json!(false)));
}

#[test]
fn a_public_calendar_and_book_picked_are_read_shown_read_only_and_removed_whole() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    // Only a folder of the listing can be picked.
    assert!(s.run("publicFolders.open", &json!({"account": account, "id": "pf-elsewhere"})).is_err());
    let opened = s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    assert_eq!((opened["name"].clone(), opened["kind"].clone()), (json!("Team / Holidays"), json!("calendar")));
    assert!(s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).is_err(), "once");
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert_eq!(request.public.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["pf-holidays", "pf-phones"]);
    // The account's list is kept in the mailbox file.
    assert!(serde_json::to_string(&s.mailbox).unwrap().contains("pf-holidays"));

    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").unwrap();
    assert!(calendar.visible, "a public calendar picked is shown");
    assert_eq!((calendar.rights, calendar.group.as_str()), (Rights::Read, "Public Folders"));
    let calendar = calendar.id;
    assert_eq!(s.mailbox.events.values().filter(|e| e.calendar == calendar).count(), 1);
    let book = s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").expect("the public book is kept as a contacts folder");
    assert!(!s.mailbox.contact_folder(book).unwrap().writable, "read-only");
    assert!(s.mailbox.contacts.values().any(|c| c.folder == book));
    // Hidden by the owner, it stays hidden at the next run.
    s.mailbox.calendars.iter_mut().find(|c| c.id == calendar).unwrap().visible = false;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(!s.mailbox.calendar(calendar).unwrap().visible);

    let closed = s.run("publicFolders.close", &json!({"id": "pf-holidays"})).unwrap();
    assert_eq!((closed["removed"].clone(), closed["events"].clone()), (json!("Team / Holidays"), json!(1)));
    assert!(s.mailbox.calendar(calendar).is_none());
    let closed = s.run("publicFolders.close", &json!({"id": "pf-phones"})).unwrap();
    assert_eq!(closed["contacts"], 1);
    assert!(s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").is_none());
    assert_eq!(s.mailbox.contacts.values().filter(|c| c.folder == book).count(), 0);
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    // The account's own calendar and book stay.
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id.is_empty()));
    assert!(s.mailbox.main_contact_folder(account).is_some());
    assert!(s.run("publicFolders.close", &json!({"id": "pf-phones"})).is_err());
}

/// A read of the calendar alone (#1274) takes the public calendars picked, and neither the public
/// address books nor a listing asked for: those wait for the account's next whole run.
#[test]
fn a_read_of_the_calendar_alone_takes_the_public_calendars_and_no_listing() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let ids = |request: &mailcraft_model::sync::EwsDirectoryRequest| request.public.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
    let alone = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Calendar, true).unwrap();
    assert_eq!((ids(&alone), alone.browse_public), (vec!["pf-holidays".to_owned()], false));
    let whole = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2), Part::Whole, false).unwrap();
    assert_eq!((ids(&whole), whole.browse_public), (vec!["pf-holidays".to_owned(), "pf-phones".to_owned()], true));
}

#[test]
fn public_folders_are_for_an_exchange_server_accounts_own_mailbox_only() {
    let mut s = Session::empty();
    assert!(s.run("publicFolders.list", &json!({})).is_err());
    let id = s.run("account.add", &json!({"email": "ada@example.org"})).unwrap()["id"].as_u64().unwrap();
    assert!(s.run("publicFolders.list", &json!({"account": id})).is_err());
}

#[test]
fn an_account_keeps_only_public_folders_that_can_be() {
    let mut account = Account {
        kind: mailcraft_model::AccountKind::Exchange,
        opened_public: vec![
            PublicFolder { id: "pf-1".into(), name: "One\nline".into(), kind: PublicFolderKind::Calendar },
            PublicFolder { id: "pf-1".into(), name: "Twice".into(), kind: PublicFolderKind::Calendar },
            PublicFolder { id: String::new(), name: "No id".into(), kind: PublicFolderKind::Contacts },
            PublicFolder { id: "x".repeat(2_000), name: "Too long".into(), kind: PublicFolderKind::Contacts },
        ],
        ..Default::default()
    };
    account.opened_public.extend((0..40).map(|n| PublicFolder {
        id: format!("pf-more-{n}"),
        name: format!("More {n}"),
        kind: PublicFolderKind::Calendar,
    }));
    account.clamp_opened_calendars();
    assert_eq!(account.opened_public.len(), mailcraft_model::MAX_PUBLIC_FOLDERS);
    assert_eq!(account.opened_public[0].name, "One line");
    assert_eq!(account.opened_public[1].id, "pf-more-0");
    // A list in a file this version can't read in part keeps what it can.
    let file = json!({"id": 1, "kind": "exchange", "openedPublic": [
        {"id": "pf-a", "name": "A", "kind": "calendar"},
        {"id": "pf-b", "kind": "notes"},
        // (An id with padding from an older build's file: the storage keeps ids unchanged and
        // won't have this one — a pick loaded under it could never be closed again, so it goes
        // at load rather than sitting in the account stuck (#1270 review).)
        {"id": " pf-padded ", "name": "Padded", "kind": "calendar"},
    ] });
    let mut read: Account = serde_json::from_value(file).unwrap();
    read.clamp_opened_calendars();
    assert_eq!(read.opened_public.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["pf-a"]);
}

#[test]
fn a_pick_the_load_clamp_drops_takes_its_cached_book_contacts_and_calendar_with_it() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    // (As an older build's file comes in: the phone list's pick carries padding. The clamp
    // drops it at load — and what a run had cached of that folder must go with it: kept on,
    // it would sit as local copies of what only the server owns, in a book nobody can close
    // again (#1270 review).)
    s.mailbox.account_mut(account).unwrap().opened_public = vec![
        PublicFolder { id: "pf-holidays".into(), name: "Team / Holidays".into(), kind: PublicFolderKind::Calendar },
        PublicFolder { id: " pf-phones ".into(), name: "Phone list".into(), kind: PublicFolderKind::Contacts },
    ];
    let cached = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").map(|c| c.id);
    s.mailbox.repair();
    let a = s.mailbox.account(account).unwrap();
    assert_eq!(a.opened_public.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["pf-holidays"], "the padded pick goes at load");
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == FolderOwner::Public), "the book it showed goes with it");
    // (Gone by its local id: an origin left out would leave the contact standing as a local
    // copy of what only the server owns — the very thing this cleanup is for (#1270 review).)
    assert!(cached.is_some_and(|id| s.mailbox.contact(id).is_none()), "and the run's contact of it is removed with it");
    // (The holidays' pick stands, so its calendar and events stay.)
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"), "a picked calendar keeps its cache");
}

#[test]
fn repair_clears_stale_public_caches_without_telling_ordinary_data_to_be_one() {
    use mailcraft_model::contact_sync::ContactFolder;
    use mailcraft_model::{Account, AccountKind, Calendar, Contact, Event, Origin, PUBLIC_GROUP};
    let (mut s, account) = session();
    // (A Microsoft account: its server lists calendars under the owner's group names, and one
    // of those can be named like our label (#1270 review).)
    s.mailbox.accounts.push(Account {
        id: 900,
        name: "Graph".into(),
        email: "graph@example.org".into(),
        kind: AccountKind::Microsoft,
        ..Default::default()
    });
    // (An own book and a stale public mirror of the file share the local id: the repair that
    // clears stale mirrors must resolve the id before it deletes anything by it.)
    s.mailbox.contact_folders.push(ContactFolder {
        id: 500,
        account,
        remote: String::new(),
        name: "Own book".into(),
        owner: FolderOwner::Own,
        writable: true,
        ..Default::default()
    });
    s.mailbox.contact_folders.push(ContactFolder {
        id: 500,
        account,
        remote: "pf-x".into(),
        name: "Stale mirror".into(),
        owner: FolderOwner::Public,
        writable: false,
        ..Default::default()
    });
    s.mailbox.contacts.insert(777, std::sync::Arc::new(Contact { id: 777, folder: 500, display_name: "Kept".into(), ..Default::default() }));
    s.mailbox.calendars.push(Calendar {
        id: 600,
        name: "Team days".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 900, id: "graph-group-1".into(), ..Default::default() },
        ..Default::default()
    });
    // (A stale public mirror with an id out of range: its events carry the old id until the
    // repair renames the calendar — they leave with it, and don't survive the move an
    // orphaning would make into a calendar of the mailbox's own (#1270 review).)
    let bad: mailcraft_model::Id = (1 << 53) + 7;
    s.mailbox.calendars.push(Calendar {
        id: bad,
        name: "Old mirror".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-gone".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.events.insert(
        880,
        std::sync::Arc::new(Event {
            id: 880,
            calendar: bad,
            title: "Old".into(),
            origin: Origin { account, id: "old-1".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.mailbox.repair();
    assert!(s.mailbox.contact(777).is_some(), "contacts of an id an own book keeps stay with it");
    assert!(s.mailbox.contact_folders.iter().any(|f| f.id == 500 && f.owner == FolderOwner::Own), "the own book stands");
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.remote == "pf-x"), "the stale mirror's row goes");
    assert!(s.mailbox.calendars.iter().any(|c| c.name == "Team days"), "a Microsoft calendar of a group named like the label is nobody's mirror");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-gone"), "the stale public calendar goes");
    assert!(s.mailbox.events.values().all(|e| e.title != "Old"), "its event goes with it, not into another calendar");
}

#[test]
fn repair_keeps_everything_that_only_shares_a_stale_rows_damaged_id() {
    use mailcraft_model::contact_sync::ContactFolder;
    use mailcraft_model::{Calendar, Contact, Event, Origin, PUBLIC_GROUP};
    let (mut s, account) = session();
    // (A picked public book and a stale one of the same account share a damaged local id: the
    // picked one stands by its pick, not by the id (#1270 review).)
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![PublicFolder { id: "pf-live".into(), name: "Team book".into(), kind: PublicFolderKind::Contacts }];
    s.mailbox.contact_folders.push(ContactFolder {
        id: 500,
        account,
        remote: "pf-live".into(),
        name: "Team book".into(),
        owner: FolderOwner::Public,
        writable: false,
        ..Default::default()
    });
    s.mailbox.contact_folders.push(ContactFolder {
        id: 500,
        account,
        remote: "pf-stale".into(),
        name: "Gone book".into(),
        owner: FolderOwner::Public,
        writable: false,
        ..Default::default()
    });
    s.mailbox
        .contacts
        .insert(778, std::sync::Arc::new(Contact { id: 778, folder: 500, display_name: "In the live book".into(), ..Default::default() }));
    // (A stale public folder row with id 0 names no book — its removal must not empty the
    // On-this-computer folder (#1270 review).)
    s.mailbox.contact_folders.push(ContactFolder {
        id: 0,
        account,
        remote: "pf-zero".into(),
        name: "Bad row".into(),
        owner: FolderOwner::Public,
        writable: false,
        ..Default::default()
    });
    s.mailbox.contacts.insert(779, std::sync::Arc::new(Contact { id: 779, folder: 0, display_name: "Local".into(), ..Default::default() }));
    // (An ordinary calendar and a stale public mirror share a local id: the ordinary one stands
    // with its events; only the mirror's own identity is stale (#1270 review).)
    s.mailbox.calendars.push(Calendar {
        id: 601,
        name: "Mine".into(),
        origin: Origin { account, id: "mine-1".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 601,
        name: "Mirror".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-mirror".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.events.insert(881, std::sync::Arc::new(Event { id: 881, calendar: 601, title: "Mines".into(), ..Default::default() }));
    // (Two bad ids whose renames cross — the first calendar is renamed onto the id the second
    // still carries: each event follows its own calendar's original id once, never into the
    // other's new one (#1270 review).)
    let bad_a: mailcraft_model::Id = (1 << 53) + 2;
    let bad_b: mailcraft_model::Id = (1 << 53) + 1;
    let mut file = serde_json::to_value(&s.mailbox).unwrap();
    file["nextId"] = serde_json::json!(bad_b);
    s.mailbox = serde_json::from_value(file).unwrap();
    s.mailbox.calendars.push(Calendar {
        id: bad_a,
        name: "First".into(),
        origin: Origin { account, id: "first-1".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: bad_b,
        name: "Second".into(),
        origin: Origin { account, id: "second-1".into(), ..Default::default() },
        ..Default::default()
    });
    // (A calendar at the largest id a file may hold: the new ids start low again, so one of the
    // renamed is given the id the other came with.)
    s.mailbox.calendars.push(Calendar {
        id: 1 << 53,
        name: "Last".into(),
        origin: Origin { account, id: "last-1".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.events.insert(882, std::sync::Arc::new(Event { id: 882, calendar: bad_a, title: "From first".into(), ..Default::default() }));
    s.mailbox.events.insert(883, std::sync::Arc::new(Event { id: 883, calendar: bad_b, title: "From second".into(), ..Default::default() }));
    s.mailbox.repair();
    assert!(s.mailbox.contact_folders.iter().any(|f| f.remote == "pf-live"), "the picked book stands on its pick");
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.remote == "pf-stale"), "the stale row goes");
    assert!(s.mailbox.contact(778).is_some(), "the picked book's contacts stay");
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.remote == "pf-zero"), "the row with no valid id goes");
    assert!(s.mailbox.contact(779).is_some(), "and the local contacts none of it belongs to stay");
    assert!(s.mailbox.calendars.iter().any(|c| c.name == "Mine"), "the ordinary calendar of the shared id stands");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-mirror"), "the mirror goes");
    assert!(s.mailbox.events.values().any(|e| e.title == "Mines"), "and its events stay with the calendar that survived");
    let first_id = s.mailbox.calendars.iter().find(|c| c.origin.id == "first-1").map(|c| c.id);
    let second_id = s.mailbox.calendars.iter().find(|c| c.origin.id == "second-1").map(|c| c.id);
    assert!(
        s.mailbox.event(882).is_some_and(|e| first_id.is_some_and(|id| e.calendar == id)),
        "the first calendar's event follows it once: {:?}",
        s.mailbox.event(882).map(|e| e.calendar)
    );
    assert!(
        s.mailbox.event(883).is_some_and(|e| second_id.is_some_and(|id| e.calendar == id)),
        "and the second's follows the second, not the first's new id: {:?}",
        s.mailbox.event(883).map(|e| e.calendar)
    );
}

/// A converted folder's snapshot row and an unrelated calendar can stand under one local number
/// — a repaired file leaves them so. Undoing the conversion found the old row by server identity
/// and then removed every row of its number: the unrelated calendar went with it and its
/// appointments followed the replacement. Only the row the identity names goes; its appointments
/// follow only while that number stands free afterwards (#1270 review round 20).
#[test]
fn undoing_a_conversion_removes_the_row_it_replaced_and_nobody_sharing_its_number() {
    let (mut s, account) = session();
    // (The mailbox as a repaired file leaves it: the folder picked, its ordinary row and an
    // unrelated calendar under one number, and the folder's mirror under another.)
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![PublicFolder { id: "cal-conv".into(), name: "Old Folder".into(), kind: PublicFolderKind::Calendar }];
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Old Folder".into(),
        origin: Origin { account, id: "cal-conv".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 41,
        name: "Old Folder".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "cal-conv".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox
        .events
        .insert(42, std::sync::Arc::new(mailcraft_model::Event { id: 42, calendar: 40, title: "Team standup".into(), ..Default::default() }));
    // An unrelated undoable step: the mailbox snapshots as it stands.
    s.run("folder.new", &json!({"name": "Receipts"})).unwrap();
    // The sync since the snapshot: the folder came back as an ordinary calendar under a number
    // of its own — the pick retired, the old row and the mirror gone.
    s.mailbox.account_mut(account).unwrap().opened_public.clear();
    s.mailbox.calendars.retain(|c| c.origin.id != "cal-conv");
    s.mailbox.calendars.push(Calendar {
        id: 50,
        name: "Old Folder".into(),
        origin: Origin { account, id: "cal-conv".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "cal-work"), "the unrelated calendar of the shared number stands through the undo");
    assert!(
        s.mailbox.event(42).is_some_and(|e| e.calendar == 40),
        "its appointment stays on the number it stands on: {:?}",
        s.mailbox.event(42).map(|e| e.calendar)
    );
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 50), "the folder stands under the number the sync gave it");
    assert!(
        s.mailbox.calendars.iter().all(|c| c.group != mailcraft_model::PUBLIC_GROUP),
        "the mirror the step restored is gone with the retired pick"
    );
}

/// A listing that calls a picked folder something else than the pick does — the server turned a
/// calendar into an address book — is no word that the address book is shown: its row stands
/// unchecked, the pick stays visible as what it is, and ticking the row of the other kind waits
/// for the owner to close the old pick. Unticking a borrowed tick would close the calendar's
/// pick and its cache (#1270 review round 20).
#[test]
fn a_listing_row_of_another_kind_does_not_borrow_the_pick_of_the_same_id() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // The saved pick: a calendar the server has since made an address book.
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![PublicFolder { id: "pf-turn".into(), name: "Room".into(), kind: PublicFolderKind::Calendar }];
    let turned = result(account, Some(vec![PublicFolder { id: "pf-turn".into(), name: "Room".into(), kind: PublicFolderKind::Contacts }]), false);
    apply_browse(&mut s, turned);
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    let rows = listed["folders"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "the listing shows the folder as the server names it today");
    assert_eq!(rows[0]["kind"], "contacts");
    assert_eq!(rows[0]["open"], false, "the address book row doesn't borrow the calendar's pick");
    let open = listed["open"].as_array().unwrap();
    assert_eq!(open.len(), 1, "the calendar pick stands as what it is");
    assert_eq!((open[0]["id"].as_str().unwrap(), open[0]["kind"].as_str().unwrap()), ("pf-turn", "calendar"));
    // Ticking the row of the other kind is refused: the folder is shown already, as a calendar.
    let again = s.run("publicFolders.open", &json!({"account": account, "id": "pf-turn"}));
    assert!(again.is_err(), "the old pick must be closed before the new kind can be opened");
}

/// An account whose own folders are all taken still shows a public address book it picked: the book
/// has a place of its own, none of the account's is dropped for it, and undoing the close brings it
/// back with its contact (#1263).
#[test]
fn a_public_book_has_its_place_beside_a_full_account() {
    use mailcraft_model::contact_sync::{ContactFolder, MAX_CONTACT_FOLDERS};
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let own = s.mailbox.contact_folders.iter().filter(|f| f.account == account).count();
    s.mailbox.contact_folders.extend((own..MAX_CONTACT_FOLDERS).map(|n| ContactFolder {
        id: 10_000 + n as u64,
        account,
        remote: format!("books/{n}"),
        name: format!("Own book {n}"),
        writable: true,
        ..Default::default()
    }));
    let applied = crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert_eq!(applied["refused"], json!(0), "{applied:?}");
    let shown = |s: &Session| {
        let book = s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones");
        let contacts = book.map_or(0, |book| s.mailbox.contacts.values().filter(|c| c.folder == book).count());
        (book.is_some(), contacts, s.mailbox.contact_folders.iter().filter(|f| f.owner.is_own()).count())
    };
    assert_eq!(shown(&s), (true, 1, MAX_CONTACT_FOLDERS));
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    assert_eq!(shown(&s), (false, 0, MAX_CONTACT_FOLDERS));
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&s), (true, 1, MAX_CONTACT_FOLDERS));
}

/// A run asked for before an address book was closed and picked again brings nothing into it: what it
/// read belongs to the selection that ended, and the next run reads the book afresh (#1263).
#[test]
fn a_run_from_before_a_close_brings_nothing_into_the_book_picked_again() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let part = crate::cmd::ews_directory::Part::Whole;
    let asked = |s: &Session| crate::cmd::ews_directory::ews_directory_request(s, account, None, None, part, false).unwrap().public_selection;
    let answer = |selection: u64| EwsDirectoryResult { public_selection: selection, ..result(account, None, true) };
    let before = asked(&s);
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &answer(before)).unwrap();
    assert!(s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").is_none(), "the old run's book is passed over");
    let now = asked(&s);
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &answer(now)).unwrap();
    assert!(s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").is_some(), "the next one's is taken in");
}

/// Asking about several appointments at once says the same of each as asking one at a time, and
/// says the truth of a batch that holds both a removed and kept appointments: the redo of the
/// removal takes away the one it removed and none of the others — the merge the answer is read
/// off is made once for all of them (#1270 review).
#[test]
fn asking_about_several_appointments_at_once_says_what_asking_one_by_one_does() {
    use mailcraft_model::Event;
    let (mut s, _) = session();
    let ids: Vec<u64> =
        (0..4).map(|n| s.mailbox.add_event(Event { calendar: 1, title: format!("Own {n}"), ..Default::default() }).unwrap()).collect();
    s.run("junk.add", &json!({"list": "safe", "entry": "z@example.org"})).unwrap();
    // (The last appointment of the batch is the one the step removes; the undo moves that step
    // onto the redo stack, where the window's question is asked of it.)
    s.run("calendar.delete", &json!({"id": ids[3]})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    let among = s.undo_removes_among(true, &ids);
    assert_eq!(among, std::collections::HashSet::from([ids[3]]), "the set holds the removed appointment and nothing else");
    assert!(among.contains(&ids[3]), "the redo takes away the appointment the step removed");
    for id in &ids[..3] {
        assert!(!among.contains(id), "and none of the appointments that stayed: {id}");
    }
    for redo in [false, true] {
        let among = s.undo_removes_among(redo, &ids);
        for id in &ids {
            assert_eq!(among.contains(id), s.undo_removes(redo, *id), "appointment {id} (redo {redo})");
        }
    }
    assert!(s.undo_removes_among(false, &ids).is_empty(), "the step now on top of the undo history touches none of them");
}

fn pick_shown(s: &Session, account: u64, id: &str) -> bool {
    s.mailbox.account(account).is_some_and(|a| a.opened_public.iter().any(|p| p.id == id))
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
fn a_public_calendar_is_read_months_back_and_a_year_ahead_with_the_stretch_on_screen() {
    use crate::cmd::ews_directory::public_stretch;
    const DAY: i64 = 86_400;
    let now = 1_794_528_000; // 13 November 2026
    // A month on screen near today: the stretch around today, with the month in it.
    let (from, to) = public_stretch(now, now - 30 * DAY, now + 20 * DAY);
    assert_eq!((from, to), (now - 92 * DAY, now + 366 * DAY));
    // A month on screen a little further back than three months is added to it.
    let (from, to) = public_stretch(now, now - 200 * DAY, now - 160 * DAY);
    assert_eq!((from, to), (now - 200 * DAY, now + 366 * DAY));
    // A month years away won't fit together with the stretch around today: the whole read keeps
    // that one — the stretch a Send/Receive is meant to read — rather than narrowing to the
    // distant month and leaving today unread. The far month is read alone by the calendar-only
    // path, which passes its dates straight through (#1270 review).
    let (from, to) = public_stretch(now, now - 1_200 * DAY, now - 1_160 * DAY);
    assert_eq!((from, to), (now - 92 * DAY, now + 366 * DAY));

    // Only a request with a public folder picked carries one.
    let (mut s, account) = session();
    // The request reads its stretch from the session clock: pinned, so the strict bounds below
    // hold whatever day the tests run on.
    s.clock.now = Some(now);
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(now), Some(now + DAY), Part::Whole, false).unwrap();
    assert_eq!((request.public_from, request.public_to), (0, 0));
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(now), Some(now + DAY), Part::Whole, false).unwrap();
    assert!(request.public_from < request.from && request.public_to > request.to, "{request:?}");
    assert_eq!((request.from, request.to), (now, now + DAY), "the account's own calendar keeps the stretch asked for");
    // A read of the calendar alone, as the owner moves (#1274), asks for the days it was given.
    let alone = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(now), Some(now + DAY), Part::Calendar, true).unwrap();
    assert_eq!((alone.public_from, alone.public_to), (now, now + DAY));
}

/// A run's result for `account` signing in as `email`, with a listing when `browsed` is given.
fn result_of(account: u64, email: &str, browsed: Option<Vec<PublicFolder>>) -> EwsDirectoryResult {
    EwsDirectoryResult {
        account,
        email: email.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: email.into(),
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        }),
        contacts: vec![ContactsDownload { account, email: email.into(), complete: true, ..Default::default() }],
        public_browsed: browsed.is_some(),
        public_listing: browsed,
        ..Default::default()
    }
}

/// A folder the owner closed while a run was on its way must not come back with it (#1263 review).
#[test]
fn a_folder_closed_while_a_run_was_on_its_way_does_not_come_back_with_it() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    // The owner closes both while the run is already on its way.
    s.run("publicFolders.close", &json!({"id": "pf-holidays"})).unwrap();
    s.run("publicFolders.close", &json!({"id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"), "the closed calendar stays gone");
    assert!(s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").is_none(), "the closed book stays gone");
    assert!(!s.mailbox.contacts.values().any(|c| c.display_name == "Front desk"), "and its contacts with it");
    // What the run brought of the account's own is taken in as always.
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id.is_empty()));
    assert!(s.mailbox.main_contact_folder(account).is_some());
}

/// The folder an agent is asked about is the one the command's own account rules resolve;
/// another account's folder of the same id is another target (#1263 review).
#[test]
fn a_question_names_the_folder_of_the_account_the_command_acts_on() {
    let mut s = Session::empty();
    let a = s
        .run("account.add", &json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://a.example.org/EWS/Exchange.asmx"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let b = s
        .run("account.add", &json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://b.example.org/EWS/Exchange.asmx"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("publicFolders.list", &json!({"account": a})).unwrap();
    apply_browse(&mut s, result(a, Some(listing()), false));
    s.run("publicFolders.list", &json!({"account": b})).unwrap();
    let staff = vec![PublicFolder { id: "pf-holidays".into(), name: "Staff list".into(), kind: PublicFolderKind::Calendar }];
    apply_browse(&mut s, result_of(b, "ben@example.org", Some(staff)));
    assert_eq!(
        crate::cmd::public_folders::described(&s, "publicFolders.open", &json!({"id": "pf-holidays"})),
        "the calendar \"Team / Holidays\" of ada@example.org"
    );
    assert_eq!(
        crate::cmd::public_folders::described(&s, "publicFolders.open", &json!({"id": "pf-holidays", "account": b})),
        "the calendar \"Staff list\" of ben@example.org"
    );
    // The target is the account the command would act on, and a folder its listing doesn't have
    // is no target at all.
    let (account, _) = crate::cmd::public_folders::target(&s, "publicFolders.open", &json!({"id": "pf-holidays", "account": b})).unwrap();
    assert_eq!(account, b);
    let (account, _) = crate::cmd::public_folders::target(&s, "publicFolders.open", &json!({"id": "pf-holidays"})).unwrap();
    assert_eq!(account, a, "without an account: the first that can show public folders");
    assert!(crate::cmd::public_folders::target(&s, "publicFolders.open", &json!({"id": "pf-nope"})).is_none());
    assert!(crate::cmd::public_folders::target(&s, "publicFolders.close", &json!({"id": "pf-holidays"})).is_none(), "nothing is shown yet");
}

/// A picked public calendar's expected series are asked against its own, wider stretch too: a
/// deleted series with days only in that stretch would go unasked otherwise (#1365 review).
#[test]
fn a_public_calendar_asks_for_its_series_across_its_own_wider_range() {
    const DAY: i64 = 86_400;
    let now = 1_765_000_000; // some Tuesday, pinned so the stretches below hold on any day
    let (mut s, account) = session();
    s.clock.now = Some(now);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // A series with its one and only day 200 days ahead: outside the day on screen, inside the
    // wide stretch a Send/Receive reads the public calendar for.
    // (`true`: the read-only descriptor of the public calendar rides the list, as in a real run —
    // events alone are taken in only once that calendar is recorded.)
    let mut full = result(account, None, true);
    full.events = vec![EventsDownload {
        account,
        calendar: "pf-holidays".into(),
        group: "Public Folders".into(),
        complete: true,
        events: vec![RemoteEvent {
            id: "s-far".into(),
            title: "Long watch".into(),
            start: now + 200 * DAY,
            end: now + 200 * DAY + 3600,
            kind: mailcraft_model::remote::RemoteEventKind::SeriesMaster,
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    }];
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &full).unwrap();
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(now), Some(now + DAY), Part::Whole, false).unwrap();
    assert!(request.series.iter().any(|ask| ask.calendar == "pf-holidays" && ask.series.iter().any(|id| id == "s-far")), "{:?}", request.series);
}

/// Two rows of one and the same server calendar: the host answers the one ask that stands under
/// that id, so a second row's expected series ride along with it — dropped, a series only the
/// second row holds would never be asked about by name. Rows of that id in another group (a
/// public mirror beside an ordinary row) keep their own ask (#1270 review round 26).
#[test]
fn rows_of_one_server_calendar_carry_their_series_into_its_ask() {
    let now = 1_765_000_000;
    let (mut s, account) = session();
    s.clock.now = Some(now);
    let mut series = |calendar: u64, id: &str, group: &str| {
        s.mailbox.calendars.push(Calendar {
            id: calendar,
            name: format!("Twin {calendar}"),
            group: group.into(),
            origin: Origin { account, id: "dup".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id: id.into(), ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    };
    series(401, "s-a", "");
    series(402, "s-b", "");
    series(403, "s-c", mailcraft_model::PUBLIC_GROUP);
    let asks = s.calendar_asks(account, true, None);
    let ordinary: Vec<_> = asks.iter().filter(|a| a.calendar == "dup" && a.group.is_empty()).collect();
    let public: Vec<_> = asks.iter().filter(|a| a.calendar == "dup" && a.group == mailcraft_model::PUBLIC_GROUP).collect();
    assert_eq!(ordinary.len(), 1, "the two rows of the ordinary calendar share its ask: {asks:?}");
    assert_eq!(public.len(), 1, "the public mirror of the same id keeps its own ask: {asks:?}");
    for id in ["s-a", "s-b"] {
        assert!(ordinary[0].series.iter().any(|asked| asked == id), "the ask carries {id}: {:?}", ordinary[0].series);
    }
    assert_eq!(public[0].series, vec!["s-c".to_string()], "and only the mirror's own series ride its ask");
}

/// Two rows of one server calendar, and the first row holds as many series as the host names in
/// one probe: the second row's series, from an event that stands before every event of the
/// first, takes the first place of the shared ask — appended behind a filled first row, the
/// host's cap would never look at it, deleted or not (#1270 review round 29).
#[test]
fn an_early_series_from_a_second_row_outranks_the_list_a_first_row_filled() {
    let now = 1_765_000_000;
    let (mut s, account) = session();
    s.clock.now = Some(now);
    for calendar in [411u64, 412] {
        s.mailbox.calendars.push(Calendar {
            id: calendar,
            name: format!("Twin {calendar}"),
            origin: Origin { account, id: "dup".into(), ..Default::default() },
            ..Default::default()
        });
    }
    let mut recurring = |calendar: u64, id: String| {
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id, ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    };
    // The second row's series first: its local event id is the smaller one.
    recurring(412, "s-early".into());
    // Then the first row with two hundred series — as many as the host names in one probe.
    for n in 0..200 {
        recurring(411, format!("s-{n:03}"));
    }
    let asks = s.calendar_asks(account, true, None);
    let ordinary: Vec<_> = asks.iter().filter(|a| a.calendar == "dup" && a.group.is_empty()).collect();
    assert_eq!(ordinary.len(), 1, "{asks:?}");
    assert_eq!(ordinary[0].series.len(), 201);
    assert_eq!(
        ordinary[0].series.first().map(String::as_str),
        Some("s-early"),
        "the earlier event's series holds the first probe slot: {:?}",
        ordinary[0].series
    );
}

/// The native run asks too: two ordinary rows of one server id, each with one series, make one
/// ask carrying both — the reader answers an ask by the server id alone, and an ask split in two
/// would leave the second row's series without a named probe, deleted or not (#1270 review
/// round 30).
#[test]
fn one_server_calendar_asks_with_both_ordinary_rows_series_in_a_run() {
    let now = 1_765_000_000;
    let (mut s, account) = session();
    s.clock.now = Some(now);
    for (calendar, id, group) in [(421u64, "s-left", "Calendars"), (422, "s-right", "Work")] {
        s.mailbox.calendars.push(Calendar {
            id: calendar,
            name: format!("Twin {calendar}"),
            group: group.into(),
            origin: Origin { account, id: "dup".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id: id.into(), ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    }
    let request = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(now - 86_400), Some(now + 86_400), Part::Whole, false).unwrap();
    let dup: Vec<_> = request.series.iter().filter(|ask| ask.calendar == "dup").collect();
    assert_eq!(dup.len(), 1, "one ask for one server id: {:?}", request.series);
    for id in ["s-left", "s-right"] {
        assert!(dup[0].series.iter().any(|asked| asked == id), "the ask carries {id}: {:?}", dup[0].series);
    }
}

#[test]
fn public_events_are_left_out_while_no_calendar_records_their_public_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (A run whose list of calendars names no main one is no whole of the account's own and
    // removes nothing — but the read-only public descriptors on it stand: the owner picked
    // them, and they wait for nothing the account's own calendars must bring (#1270 review).
    // The calendar is read-only from the descriptor, and the events come to that row — never to
    // one made on the way with default edit rights.)
    let mut whole = result(account, None, true);
    if let Some(list) = &mut whole.calendars {
        list.calendars.retain(|c| !c.main);
    }
    // Events alone, before any descriptor of their calendar: left out.
    let mut alone = whole.clone();
    alone.calendars = None;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &alone).unwrap();
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "{:?}", s.mailbox.calendars);
    assert!(!s.mailbox.events.values().any(|e| e.title == "Summer break"), "{:?}", s.mailbox.events);
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &whole).unwrap();
    let row = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays");
    assert!(row.is_some_and(|c| c.rights == Rights::Read), "{:?}", s.mailbox.calendars);
    assert!(s.mailbox.events.values().any(|e| e.title == "Summer break"), "{:?}", s.mailbox.events);
}

#[test]
fn shown_public_folders_and_their_data_goes_when_the_exchange_server_changes() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-holidays"));
    assert!(s.mailbox.events.values().any(|e| e.title == "Summer break"));
    assert!(s.mailbox.contacts.values().any(|c| c.display_name == "Front desk"));
    // (A public folder's id belongs to the server that listed it: a changed server leaves no
    // listing standing and nothing shown from the old one (#1365 review).)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://backup.example.org/EWS/Exchange.asmx"}})).unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["listed"], false);
    assert!(listed["open"].as_array().unwrap().is_empty());
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"));
    assert!(s.mailbox.events.values().all(|e| e.title != "Summer break"));
    assert!(s.mailbox.contacts.values().all(|c| c.display_name != "Front desk"));
    // (An unchanged account keeps what is shown: the same settings edited back change nothing.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("account.edit", &json!({"id": account, "displayName": "Ada L."})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
}

#[test]
fn changing_the_address_is_a_server_change_when_the_sign_in_is_the_address() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (The server names no user name, so the address is the sign-in: changing it signs in
    // somewhere else in the owner's name (#1365 review).)
    s.run("account.edit", &json!({"id": account, "email": "ada.two@example.org"})).unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["listed"], false);
    // (While a user name is named, the address alone changes no sign-in, but what is asked.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut again = result(account, Some(listing()), false);
    again.email = "ada.two@example.org".into();
    again.username = "EXAMPLE\\ada".into();
    if let Some(list) = &mut again.calendars {
        list.email = "ada.two@example.org".into();
    }
    for book in &mut again.contacts {
        book.email = "ada.two@example.org".into();
    }
    apply_browse(&mut s, again);
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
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
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1, "the folder shown is that server's still, by the same sign-in");
}

#[test]
fn an_answer_over_the_old_server_is_worthless_although_the_new_one_lists_the_same_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    let params = json!({"account": account, "id": "pf-holidays"});
    let what = crate::agent::describe(&s, "publicFolders.open", &params);
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.open", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.open", &params).is_ok(), "unchanged");
    // (The server changes and its listing answers with a folder of the very same id, name and
    // kind — behind it stands another folder than the one the owner was shown (#1270 review).)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://backup.example.org/EWS/Exchange.asmx"}})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    let refused = shown.check(&s, "publicFolders.open", &params).err().unwrap();
    assert!(refused.contains("has changed"), "{refused}");
}

#[test]
fn a_cut_public_listing_says_it_did_not_reach_every_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (A tree too wide for one walk: the listing is honest about the folders it left.)
    let mut cut = result(account, Some(listing()), false);
    cut.public_partial = true;
    apply_browse(&mut s, cut);
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["truncated"], true);
    assert_eq!(listed["listed"], true);
    // (A walk that gets through takes the notice back.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["truncated"], false);
}

#[test]
fn the_same_sign_in_spelled_otherwise_keeps_the_public_folders() {
    let (mut s, account) = session();
    // (Address sign-in: no user name, the account's address signs in.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (The server takes its sign-in however it is spelled, and a user name filled in with the
    // account's own address is the address sign-in (#1270 review).)
    s.run("account.edit", &json!({"id": account, "email": "ADA@Example.ORG"})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "ada@example.org"}}))
        .unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
    // (A named sign-in is a new one: shown folders go, and come back with a fresh listing.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let mut listed_run = result(account, Some(listing()), false);
    listed_run.username = "EXAMPLE\\ada".into();
    apply_browse(&mut s, listed_run);
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (A case-only change of the named sign-in is nobody's new sign-in.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "example\\ADA"}}))
        .unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
    // (A different sign-in still clears.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\bob"}}))
        .unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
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
    let mut listed = result(account, Some(listing()), false);
    listed.username = "EXAMPLE\\Élodie".into();
    apply_browse(&mut s, listed);
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (The very same name, spelled with the lower-case letter the guard folds to.)
    s.run("account.edit", &json!({"id": account, "ews": ews("example\\élodie")})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1, "the edit guard and the identity agree on one sign-in");
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["listed"], true, "the listing stands through a case-only edit");
    // (A genuinely different name — beyond the case fold — still clears.)
    s.run("account.edit", &json!({"id": account, "ews": ews("example\\élodie2")})).unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
}

#[test]
fn undoing_the_server_edit_forgets_the_other_server_s_public_folders() {
    let (mut s, account) = session();
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://other.example.org/EWS/Exchange.asmx", "username": ""}})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    // (The folders are shown without a step of their own and their items read after: the undo
    // then crosses the server change with the data really in the mailbox — a run's answer for a
    // folder nobody shows is dropped, and its absence would prove nothing (#1270 review).)
    for pick in listing() {
        s.mailbox.account_mut(account).unwrap().opened_public.push(pick);
    }
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"));
    assert!(s.mailbox.contacts.values().any(|c| c.origin.account == account && c.origin.id == "c-1"));
    // (The step back over the edit that moved the account: the folders listed on the other
    // server, and what was read of them, don't stay under the old one (#1365 review).)
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"));
    assert!(!s.mailbox.contacts.values().any(|c| c.origin.account == account && c.origin.id == "c-1"));
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == mailcraft_model::contact_sync::FolderOwner::Public));
    assert_eq!(s.run("publicFolders.listed", &json!({"account": account})).unwrap()["listed"], false);
}

#[test]
fn undoing_the_open_forgets_what_a_run_brought_of_the_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    // (The run comes between the open and the undo: its contacts are in the mailbox outside any
    // undo step, and an undone open must not leave them under a folder nobody shows.)
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(s.mailbox.contacts.values().any(|c| c.origin.account == account && c.origin.id == "c-1"));
    assert!(s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == mailcraft_model::contact_sync::FolderOwner::Public));
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
    assert!(!s.mailbox.contacts.values().any(|c| c.origin.account == account && c.origin.id == "c-1"));
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == mailcraft_model::contact_sync::FolderOwner::Public));
    // (Done again, the folder is shown once more; the next run reads it whole.)
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
}

#[test]
fn a_public_group_events_download_makes_its_calendar_read_only() {
    let (mut s, account) = session();
    // (A download that names the public group only merges for a folder the owner has shown: a
    // closed folder's answer — an in-flight read that arrives after the close — must not
    // re-create the mirror the owner just dismissed (#1365 review).)
    let download = mailcraft_model::remote::EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-new".into(),
        group: "Public Folders".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: Vec::new(),
        ..Default::default()
    };
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).is_err(), "no pick, no merge");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-new"), "and no calendar for a folder the owner doesn't show");
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-new".into(),
        name: "Public Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    // (Shown, it comes on the way — read-only: the default rights would let local edits queue
    // against a folder that never takes them (#1270 review).)
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-new").unwrap();
    assert_eq!(calendar.rights, mailcraft_model::Rights::Read);
    assert_eq!(calendar.group, "Public Folders");
}

#[test]
fn an_own_calendar_of_the_same_id_as_a_listed_public_folder_survives_the_undo() {
    let (mut s, account) = session();
    // (The server calls one of the account's own calendars by an id that a later listing of the
    // other server's public folders happens to know too: undoing the server edit forgets the
    // public folders it knows — the own calendar is not one of them (#1270 review).)
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Look-alike".into(),
        group: "My Calendars".into(),
        visible: true,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://other.example.org/EWS/Exchange.asmx", "username": ""}})).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == id && c.group == "My Calendars"));
}

#[test]
fn a_public_descriptor_of_an_own_calendars_id_is_refused_when_it_is_applied() {
    let (mut s, account) = session();
    // (The server hands one folder id twice: the pick of a public folder carries the id of one
    // of the account's own calendars. Taking it would turn the owner's own calendar read-only
    // and drop its events when the pick closes — the own calendar stands (#1270 review). The
    // folder is shown, so the descriptor reaches the collision filter rather than going
    // unheard as an unpicked one would; the list brings no main calendar, as a run over the
    // owner's picks alone looks (#1270 review).)
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Look-alike".into(),
        group: "My Calendars".into(),
        visible: true,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let mut res = result(account, None, false);
    {
        let list = res.calendars.as_mut().unwrap();
        list.calendars.clear();
        list.calendars.push(RemoteCalendar {
            id: "pf-holidays".into(),
            name: "Team / Holidays".into(),
            group: "Public Folders".into(),
            rights: Rights::Read,
            ..Default::default()
        });
    }
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &res).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.id == id).unwrap();
    assert_eq!(calendar.group, "My Calendars");
    assert_eq!(calendar.name, "Look-alike");
    assert_ne!(calendar.rights, Rights::Read);
    // (No second calendar was made under the same id: the refused descriptor never became a
    // calendar of its own.)
    assert_eq!(s.mailbox.calendars.iter().filter(|c| c.origin.account == account && c.origin.id == "pf-holidays").count(), 1);
    assert!(s.mailbox.events.is_empty(), "{:?}", s.mailbox.events);
}

/// A complete list naming the main calendar and a public descriptor that collides with one of
/// the account's own calendars: the descriptor is refused and the list is not taken whole —
/// taken whole, the sweep of unlisted ids would remove the own calendar standing there with its
/// events, the very loss the refusal is there to prevent (#1270 review).
#[test]
fn a_refused_public_descriptor_keeps_the_own_calendar_from_the_removal_sweep() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Look-alike".into(),
        group: "My Calendars".into(),
        visible: true,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (The folder is picked: the refusal must come from the collision with the cached own
    // calendar, not from the unpicked-folder check standing in front of it (#1270 review
    // round 29).)
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let event = s
        .mailbox
        .add_event(Event { calendar: id, origin: Origin { account, id: "ev-l".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Read,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(false), "a list that held a refused descriptor isn't taken whole: {answer}");
    assert!(s.mailbox.calendar(id).is_some(), "the own calendar stands: the sweep may not name it unlisted");
    assert!(s.mailbox.event(event).is_some(), "and its events stand with it");
    let calendar = s.mailbox.calendar(id).unwrap();
    assert_eq!(calendar.name, "Look-alike");
    assert_ne!(calendar.rights, Rights::Read, "the refused descriptor never restyled the own calendar");
}

/// A public descriptor that claims to be the main calendar as well: read under the main
/// calendar's empty id, it would turn the owner's own calendar into a read-only public mirror.
/// It is refused and the list isn't taken whole (#1365 review).
#[test]
fn a_public_descriptor_claiming_the_main_calendar_is_refused() {
    let (mut s, account) = session();
    // (The account's own main calendar comes in first, as a full run brings it.)
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    let main = s
        .mailbox
        .calendars
        .iter()
        .find(|c| c.origin.account == account && c.origin.id.is_empty())
        .map(|c| c.id)
        .expect("the account's main calendar");
    let was = (s.mailbox.calendar(main).unwrap().group.clone(), s.mailbox.calendar(main).unwrap().rights);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar {
                id: "pf-holidays".into(),
                name: "Team / Holidays".into(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                rights: Rights::Read,
                main: true,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(false), "a list that held a refused descriptor isn't taken whole: {answer}");
    let calendar = s.mailbox.calendar(main).unwrap();
    assert_eq!((calendar.group.as_str(), calendar.rights), (was.0.as_str(), was.1), "the main calendar stays the owner's own: {calendar:?}");
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"), "and no mirror stands under the pick");
}

/// The refused main claim doesn't count as a main: the list is then no different from one that
/// never said, and the no-main policy stands with it — an ordinary descriptor beside the refused
/// one is not settled in as a secondary calendar either (#1270 review).
#[test]
fn a_refused_public_main_leaves_the_ordinary_descriptors_unsettled() {
    let (mut s, account) = session();
    // (The account's own main calendar comes in first, as a full run brings it.)
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-raw".into(), name: "Birthday-ish".into(), ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Read,
                    main: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(false), "a refused main claim leaves the list saying nothing: {answer}");
    assert!(
        s.mailbox.calendars.iter().all(|c| c.origin.id != "own-raw"),
        "the ordinary descriptor is no secondary on a list the no-main policy can't trust: {:?}",
        s.mailbox.calendars
    );
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays"), "and no mirror stands under the pick");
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

/// Another server may name a calendar group like our public folders' label; such a descriptor is
/// nobody's mirror and is not dropped for standing on a cached calendar's id — only Exchange has
/// public folders to clash with. Dropping it left the cached calendar unnamed by the complete
/// list, and the removal pass took it and its events (#1270 review).
#[test]
fn a_graph_group_named_like_public_folders_is_nobody_s_mirror() {
    use mailcraft_model::Event;
    let mut s = Session::empty();
    // (A Graph account — one that signs in through Microsoft: `kind` is what makes it one; with
    // only mail servers the account is a plain IMAP one and the regression below is never
    // reached.)
    let added = s.run("account.add", &json!({"email": "ben@example.org", "kind": "microsoft"})).unwrap();
    let account = added["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().kind, mailcraft_model::AccountKind::Microsoft);
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Old name".into(),
        group: String::new(),
        visible: true,
        origin: Origin { account, id: "g-1".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(Event { calendar: id, origin: Origin { account, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "g-1".into(), name: "Server group".into(), group: mailcraft_model::PUBLIC_GROUP.into(), ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let kept = s.mailbox.calendar(id).expect("a list's group name is no mirror claim: the calendar stands");
    assert_eq!(kept.name, "Server group", "and the descriptor updated it: it wasn't dropped as a mirror claim");
    assert!(s.mailbox.event(event).is_some(), "and its events stand with it");
}

#[test]
fn a_public_events_download_of_an_own_calendars_id_is_refused() {
    let (mut s, account) = session();
    // (The same collision as a bare events download, as a run that couldn't check the inventory
    // might bring it: merge_events refuses it and changes nothing (#1270 review). The folder is
    // picked first: without the pick the merge would refuse the unshown folder whether or not
    // the collision check exists.)
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Look-alike".into(),
        group: "My Calendars".into(),
        visible: true,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-holidays".into(),
        group: "Public Folders".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-1".into(), title: "Summer break".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let refusal = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).expect_err("the download is refused");
    assert!(refusal.to_string().contains("stands for one of the account's own calendars"), "the collision itself is what refuses it: {refusal}");
    assert!(s.mailbox.events.is_empty());
    let calendar = s.mailbox.calendars.iter().find(|c| c.id == id).unwrap();
    assert_eq!(calendar.group, "My Calendars");
    assert_ne!(calendar.rights, Rights::Read);
}

#[test]
fn a_user_name_of_only_blanks_signs_in_with_the_address() {
    let (mut s, account) = session();
    // (A mailbox that carries a user name of blanks — the server names nobody, so the address
    // signs in, as if the field were empty (#1270 review).)
    s.mailbox.account_mut(account).unwrap().ews.as_mut().unwrap().username = "  ".to_owned();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": ""}})).unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "ada@example.org"}}))
        .unwrap();
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
    // (A named sign-in is another one.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx", "username": "EXAMPLE\\ada"}}))
        .unwrap();
    assert!(s.mailbox.account(account).unwrap().opened_public.is_empty());
}

#[test]
fn an_account_that_is_no_id_is_refused_not_guessed() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (A value that is present but no id names no account: guessing would act on the first one
    // while another may carry the same folder id (#1365 review).)
    for junk in [json!("2"), json!({}), json!(0), json!(-1), json!(true)] {
        // (The close names the folder that IS shown: a guess at an account would take it away
        // where the old parser took the junk for "no account named" (#1365 review).)
        assert!(s.run("publicFolders.open", &json!({"account": junk, "id": "pf-phones"})).is_err(), "{junk}");
        assert!(s.run("publicFolders.close", &json!({"account": junk, "id": "pf-holidays"})).is_err(), "{junk}");
    }
    assert_eq!(s.mailbox.account(account).unwrap().opened_public.len(), 1);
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
#[test]
fn a_rename_beyond_the_shown_text_is_another_question() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (A deep path: the leaf name tells the folders apart, so a long ancestor path must give way
    // before it is cut away — two folders sharing that path would otherwise ask the same
    // question (#1270 review).)
    let deep = format!("{} / Holidays", "Annual leave planning ".repeat(6));
    let found = vec![PublicFolder { id: "pf-holidays".into(), name: deep, kind: PublicFolderKind::Calendar }];
    apply_browse(&mut s, result(account, Some(found), false));
    let params = json!({"account": account, "id": "pf-holidays"});
    let what = crate::agent::describe(&s, "publicFolders.open", &params);
    assert!(what.contains("Holidays"), "the leaf name stays in sight: {what}");
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.open", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.open", &params).is_ok(), "unchanged");
    // (A refresh renames the folder beyond where the old text was cut: the displayed part reads
    // as before, but the folder behind the yes is another one — the full name is bound apart
    // from the shown text.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let renamed = vec![PublicFolder {
        id: "pf-holidays".into(),
        name: format!("{} / On call", "Annual leave planning ".repeat(6)),
        kind: PublicFolderKind::Calendar,
    }];
    apply_browse(&mut s, result(account, Some(renamed), false));
    let refused = shown.check(&s, "publicFolders.open", &params).err().unwrap();
    assert!(refused.contains("has changed"), "{refused}");
}

#[test]
fn two_long_names_shown_alike_are_still_two_questions() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (Two leaves that only differ past where a head-only cut would fall: the shown name keeps
    // the tail as well, so the questions read apart (#1365 review); the binding to the whole
    // folder guards the rest.)
    let stem = "Annual leave planning ".repeat(6);
    let found = vec![PublicFolder { id: "pf-holidays".into(), name: format!("Team / {stem}-AAA"), kind: PublicFolderKind::Calendar }];
    apply_browse(&mut s, result(account, Some(found), false));
    let params = json!({"account": account, "id": "pf-holidays"});
    let what = crate::agent::describe(&s, "publicFolders.open", &params);
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.open", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.open", &params).is_ok(), "unchanged");
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let renamed = vec![PublicFolder { id: "pf-holidays".into(), name: format!("Team / {stem}-BBB"), kind: PublicFolderKind::Calendar }];
    apply_browse(&mut s, result(account, Some(renamed), false));
    let after = crate::agent::describe(&s, "publicFolders.open", &params);
    assert_ne!(after, what, "a name differing only past the head cut shows its tail: two questions, not one");
    let refused = shown.check(&s, "publicFolders.open", &params).err().unwrap();
    assert!(refused.contains("has changed"), "{refused}");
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
    apply_browse(&mut s, result(account, Some(listing()), false));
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

/// The server-edit cleanup cuts the account's public listing, its shown folders and a pending
/// browse just as a removal does — an account whose mail isn't here yet lets the server be
/// changed. The post-execution refusal, an appointment of the account the owner is changing,
/// must hand all of that back; an edit that goes through takes the listing with it as usual
/// (#1270 review).
#[test]
fn a_refused_server_edit_keeps_the_public_listing() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    // (The owner is changing an appointment of the shown folder: the server-edit cleanup reaches
    // it, and that is where it will be refused — after the listing is gone.)
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
    // (The browse asked again after the cached listing: pending, and due for the new server —
    // or for none of this, when the edit is refused.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    s.owner_changing = vec![event];
    s.agent = Some(crate::agent::Class::ALL.to_vec());
    let refused = s.run("account.edit", &json!({"id": account, "ews": {"url": "https://backup.example.org/EWS/Exchange.asmx"}}));
    s.agent = None;
    s.owner_changing = Vec::new();
    assert!(refused.unwrap_err().to_string().contains("the owner is changing in the window"));
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["listed"], true, "the refused edit hands the cached listing back");
    assert_eq!(listed["folders"].as_array().map_or(0, |f| f.len()), 2, "whole: {:?}", listed["folders"]);
    assert_eq!(listed["pending"], true, "and the browse asked for before it");
    assert!(s.mailbox.account(account).unwrap().opened_public.iter().any(|o| o.id == "pf-holidays"), "the shown folder stands too");
    // (The owner's own server change is another matter: it stands, and the old server's listing
    // and browse go with it.)
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://backup2.example.org/EWS/Exchange.asmx"}})).unwrap();
    let after = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(after["listed"], false, "an edit that goes through invalidates the listing");
}

#[test]
fn undoing_an_unrelated_edit_keeps_an_open_folder_s_data() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    // (An undoable edit, and the first calendar download after its snapshot: the run's calendar
    // came in outside any undo step, and undoing the edit must not leave the shown folders
    // without it (#1270 review).)
    // (The clock stamped before the step: while the mailbox had no times its zone was still open,
    // and an undo across an unstamped clock leaves the run's events by the clock rule (#1674).)
    s.mailbox.zone = s.zone().id().to_owned();
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").unwrap().id;
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == calendar), "the calendar stays with its open folder");
    assert!(s.mailbox.events.values().any(|e| e.calendar == calendar), "and its events with it");
    assert!(s.mailbox.contacts.values().any(|c| c.origin.account == account && c.origin.id == "c-1"), "the run's contacts too");
    assert!(s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == FolderOwner::Public), "and the book it came in under");
    // (Done again and back once more: the folder keeps its data either way.)
    s.run("edit.redo", &json!({})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == calendar));
}

/// An undone server edit that has to leave a folder's calendar standing (an appointment made here
/// is on it, and there is no room for a calendar of the mailbox's own) says why (CodeRabbit on
/// #3184). Only a damaged or overfull file gets there.
#[test]
fn an_undo_that_cant_close_a_folder_s_calendar_says_why() {
    let (mut s, account) = session();
    s.mailbox.calendars.clear();
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    while s.mailbox.calendars.len() <= crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, subscription: Some(Default::default()), ..Default::default() });
    }
    s.mailbox.add_event(mailcraft_model::Event { calendar: 500, title: "Mine".into(), ..Default::default() }).unwrap();
    s.run("account.edit", &json!({"id": account, "ews": {"url": "https://backup2.example.org/EWS/Exchange.asmx"}})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 500), "the calendar stays");
    assert!(s.undo_said().iter().any(|line| line.contains("no room for a calendar")), "{:?}", s.undo_said());
}

/// A public folder that a list turned into an ordinary calendar after a step, with the clock
/// moved since: undoing the step keeps the appointment made here on the folder's calendar
/// (CodeRabbit on #3184).
#[test]
fn an_undo_across_a_clock_change_keeps_an_unsent_appointment_of_a_turned_folder() {
    undone_after_the_folder_turned(true);
}

/// The same with the clock as it was, in a mailbox with no calendar of its own at the step: the
/// appointment stays in the one made when the folder turned, and no second one is made beside it.
#[test]
fn an_undo_after_a_folder_turned_makes_no_second_calendar_of_the_mailbox_s_own() {
    undone_after_the_folder_turned(false);
}

fn undone_after_the_folder_turned(clock_moves: bool) {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-x".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    if !clock_moves {
        s.mailbox.calendars.clear();
    }
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let made = s.mailbox.add_event(mailcraft_model::Event { calendar: 500, title: "Mine".into(), ..Default::default() }).unwrap();
    // (And one a damaged file left there that is another account's, on that one's server.)
    let other = s.mailbox.add_account(Account { email: "bo@example.org".into(), ..Default::default() });
    let theirs = Origin { account: other, id: "ev-bo".into(), ..Default::default() };
    s.mailbox.add_event(mailcraft_model::Event { calendar: 500, title: "Theirs".into(), origin: theirs.clone(), ..Default::default() }).unwrap();
    s.mailbox.zone = s.zone().id().to_owned();
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-x".into(), name: "Team".into(), rights: Rights::Edit, ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.mailbox.event(made).is_some(), "the turn moved it to a calendar of the mailbox's own");
    assert!(!pick_shown(&s, account, "pf-x"), "the folder turned ordinary");
    if clock_moves {
        s.prefs.time_zone = "Pacific/Auckland".into();
    }
    s.run("edit.undo", &json!({})).unwrap();
    assert!(!pick_shown(&s, account, "pf-x"), "the undo keeps it ordinary: the clock case ran over the turned folder");
    let kept = s.mailbox.events.values().find(|e| e.title == "Mine");
    let kept = kept.unwrap_or_else(|| panic!("the appointment made here is gone"));
    assert!(s.mailbox.calendars.iter().any(|c| c.id == kept.calendar), "and it stands on a calendar: {}", kept.calendar);
    let other = s.mailbox.events.values().find(|e| e.title == "Theirs");
    let other = other.unwrap_or_else(|| panic!("the other account's appointment is gone (CodeRabbit on #3184)"));
    assert_eq!((&other.origin, other.calendar), (&theirs, kept.calendar), "still that account's");
    if !clock_moves {
        let own: Vec<u64> = s.mailbox.calendars.iter().filter(|c| c.is_own()).map(|c| c.id).collect();
        assert_eq!(own, [kept.calendar], "one calendar of the mailbox's own, with the appointment in it");
    }
}

#[test]
fn an_undo_before_the_clock_was_set_keeps_the_downloaded_events() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    // (The same, with the clock not yet stamped at the step: the first download brings the zone
    // with its events. The step has no times of its own to keep apart, so the events come over
    // with that clock rather than being dropped by it (#1270 review).)
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").unwrap().id;
    // (A deletion waiting to go, of an appointment gone on both sides, goes on waiting: only a
    // change of an event the clock leaves behind stays behind with it (#1270 review).)
    let deletion = mailcraft_model::remote::EventChange {
        account,
        kind: mailcraft_model::remote::EventChangeKind::Delete,
        event: 9_999,
        remote: "gone-on-the-server".into(),
        ..Default::default()
    };
    s.mailbox.event_changes.push(deletion.clone());
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == calendar), "the calendar stays with its open folder");
    assert!(s.mailbox.events.values().any(|e| e.calendar == calendar), "its events come over with their clock");
    assert!(s.mailbox.event_changes.contains(&deletion), "the waiting deletion still waits: {:?}", s.mailbox.event_changes);
}

#[test]
fn the_undo_preview_names_the_contacts_an_undone_open_takes() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let contact = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").unwrap().id;
    // (The undo itself takes the run's contact with the undone open; the preview runs the same
    // rules, so it doesn't promise what the undo then takes anyway (#1270 review).)
    let (messages, gone) = s.undo_takes(false);
    assert!(messages.is_empty());
    assert!(gone.iter().any(|g| g == &format!("contact {contact}")), "{gone:?}");
    assert!(s.undo_removes(false, contact), "the item preview sees it too");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(!s.mailbox.contacts.contains_key(&contact));
    // (With the book shown again and its data read once more, an unrelated step's preview takes
    // nothing of it: the removal rides on the open being undone, not on any step.)
    s.run("edit.redo", &json!({})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let contact = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").unwrap().id;
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    let (_, gone) = s.undo_takes(false);
    assert!(!gone.iter().any(|g| g.starts_with("contact ")), "{gone:?}");
    assert!(!s.undo_removes(false, contact));
}

#[test]
fn a_padded_folder_id_is_never_shown_nor_asked() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    // (The engine's storage trims an id and won't keep one with whitespace: a pick made under
    // such an id would be stored apart from what the merge keeps and out of reach of a close —
    // so a folder that comes in with one is never shown, and asking for it by that id is
    // refused (#1270 review).)
    let found = vec![
        PublicFolder { id: " pf-holidays ".into(), name: "Team / Padded".into(), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-holidays".into(), name: "Team / Holidays".into(), kind: PublicFolderKind::Calendar },
    ];
    apply_browse(&mut s, result(account, Some(found), false));
    let shown = s.public_folders[&account].folders.clone().unwrap_or_default();
    assert_eq!(shown.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["pf-holidays"], "only an id the storage keeps unchanged is shown");
    // (A folder the listing left out is still a folder the tree holds: the listing says it isn't
    // the whole tree, rather than reading as a smaller tree than there is (#1270 review).)
    assert!(s.public_folders[&account].truncated, "a listing that had to leave a folder out isn't whole");
    let refused = s.run("publicFolders.open", &json!({"account": account, "id": " pf-holidays "})).unwrap_err().to_string();
    assert!(refused.contains("isn't a folder's id"), "{refused}");
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    let refused = s.run("publicFolders.close", &json!({"account": account, "id": " pf-holidays "})).unwrap_err().to_string();
    assert!(refused.contains("isn't a folder's id"), "{refused}");
}

#[test]
fn the_undo_preview_keeps_the_events_that_came_before_the_clock_was_set() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").unwrap().id;
    let event = s.mailbox.events.values().find(|e| e.calendar == calendar).unwrap().id;
    // (What the undo keeps, its preview mustn't promise to take away: the step's mailbox had no
    // clock yet, and the events come over with the clock they came in on — the agent gate asks
    // this question before letting an unrelated undo through (#1270 review).)
    assert!(!s.undo_removes(false, event), "the preview keeps what the undo keeps");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.events.contains_key(&event), "and the undo does keep it");
}

/// A folder the sync made an ordinary calendar of after an unrelated step: the undo keeps the new
/// calendar and what it downloaded, and its preview says so — the event is no appointment the undo
/// takes away (#1270 review).
#[test]
fn the_undo_preview_keeps_the_events_of_a_calendar_a_sync_made_of_a_picked_folder() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.mailbox.zone = s.zone().id().to_owned();
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    // (The server calls the folder an ordinary calendar from now on, and the run reads it so.)
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-holidays".into(), name: "Holidays".into(), rights: Rights::Edit, ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!pick_shown(&s, account, "pf-holidays"), "the sync retired the pick");
    crate::cmd::remote::merge_events(
        &mut s.mailbox,
        &EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent {
                id: "ev-new".into(),
                title: "Summer break".into(),
                start: 1_782_892_800,
                end: 1_782_896_400,
                ..Default::default()
            }],
            ..Default::default()
        },
        &|_| 0,
    )
    .unwrap();
    let event = s.mailbox.events.values().find(|e| e.origin.id == "ev-new").expect("the appointment came down").id;
    assert!(!s.undo_removes(false, event), "the preview keeps what the undo keeps");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.events.contains_key(&event), "and the undo does keep it");
}

#[test]
fn the_undo_preview_keeps_the_events_of_a_shown_folder_s_new_calendar() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.mailbox.zone = s.zone().id().to_owned();
    s.run("account.edit", &json!({"id": account, "name": "Ada L."})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").unwrap().id;
    let event = s.mailbox.events.values().find(|e| e.calendar == calendar).unwrap().id;
    // (The clock was stamped before the step, yet the step's snapshot never had this calendar:
    // the folder stays shown and its calendar comes back with it, events included — so the
    // preview mustn't count the event as taken (#1270 review).)
    assert!(!s.undo_removes(false, event), "the preview keeps what the undo keeps");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.events.contains_key(&event), "and the undo does keep it");
}

#[test]
fn undoing_a_close_brings_the_book_and_its_contact_back_whole() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let contact = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").unwrap().id;
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    // (The pick is back, so the book it showed and the contact the run brought belong here too:
    // the folder table, the contact's link to its server and the notes waiting for it must all
    // say the book is shown again — nothing of it queues a server write (#1270 review).)
    assert!(
        s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones"),
        "the book comes back with its pick"
    );
    let c = s.mailbox.contact(contact).unwrap_or_else(|| panic!("the run's contact is back"));
    assert!(c.origin.is_remote(), "the contact keeps its link to its server");
    assert!(!s.mailbox.contact_changes.iter().any(|n| n.contact == contact), "nothing of a shown public book waits to be sent");
    // (Done again: the close stands, book and contact gone with it — the restored folder only
    // rides on the pick being shown.)
    s.run("edit.redo", &json!({})).unwrap();
    assert!(
        !s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones"),
        "redo closes the book again"
    );
    assert!(!s.mailbox.contacts.contains_key(&contact), "and the contact with it");
    // (Undo → redo → undo: the second undo brings the book back whole again — the redo's cleanup
    // took the contact outside the recorded step, so it must still be restored with the book
    // (#1270 review).)
    s.run("edit.undo", &json!({})).unwrap();
    assert!(
        s.mailbox.contact_folders.iter().any(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones"),
        "the second undo brings the book back"
    );
    let c = s.mailbox.contact(contact).unwrap_or_else(|| panic!("the second undo brings the contact back too"));
    assert!(c.origin.is_remote(), "and the contact keeps its link to its server");
    assert!(!s.mailbox.contact_changes.iter().any(|n| n.contact == contact), "and nothing waits to be sent for it");
}

#[test]
fn late_public_events_for_a_closed_folder_make_no_calendar_even_without_a_calendar_list() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    let mut late = result(account, None, true);
    late.calendars = None;
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &late).unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "{:?}", s.mailbox.calendars);
    assert!(s.mailbox.events.values().all(|e| e.title != "Summer break"));
}

#[test]
fn a_list_without_a_main_calendar_brings_only_picked_public_ones() {
    let (mut s, account) = session();
    // (Never picked: the label and read rights alone are no reason to take it.)
    let mut unpicked = result(account, None, true);
    if let Some(list) = &mut unpicked.calendars {
        list.calendars.retain(|c| !c.main);
    }
    unpicked.events.clear();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &unpicked).unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "{:?}", s.mailbox.calendars);
}

#[test]
fn a_removed_account_leaves_no_listing_behind() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    assert!(s.public_folders.contains_key(&account));
    s.run("account.remove", &json!({"id": account})).unwrap();
    assert!(!s.public_folders.contains_key(&account));
}

#[test]
fn only_an_exchange_servers_own_account_keeps_public_picks() {
    let pick = PublicFolder { id: "pf-a".into(), name: "A".into(), kind: PublicFolderKind::Contacts };
    let mut local = Account { opened_public: vec![pick.clone()], ..Default::default() };
    local.clamp_opened_calendars();
    assert!(local.opened_public.is_empty());
    // An online archive is an Exchange account too, and shows no public folders.
    let mut archive = Account { kind: mailcraft_model::AccountKind::Exchange, archive_of: Some(1), opened_public: vec![pick], ..Default::default() };
    archive.clamp_opened_calendars();
    assert!(archive.opened_public.is_empty());
}

#[test]
fn repair_leaves_an_ordinary_calendar_that_shares_a_stale_mirrors_server_id() {
    let (mut s, account) = session();
    let row = |id: u64, name: &str, group: &str| Calendar {
        id,
        name: name.into(),
        group: group.into(),
        origin: Origin { account, id: "same-id".into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.calendars.push(row(700, "Mine", "My Calendars"));
    s.mailbox.calendars.push(row(701, "Mirror", mailcraft_model::PUBLIC_GROUP));
    s.mailbox.repair();
    assert!(s.mailbox.calendars.iter().any(|c| c.name == "Mine"), "{:?}", s.mailbox.calendars);
    assert!(s.mailbox.calendars.iter().all(|c| c.name != "Mirror"), "{:?}", s.mailbox.calendars);
}

#[test]
fn closing_a_book_a_file_held_twice_takes_the_contacts_of_both_rows() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let mut second = s.mailbox.contact_folders.iter().find(|f| f.remote == "pf-phones").unwrap().clone();
    second.id = 9_001;
    s.mailbox.contact_folders.push(second);
    let contact = s.mailbox.contacts.values().find(|c| c.display_name == "Front desk").unwrap().id;
    s.mailbox.contact_mut(contact).unwrap().folder = 9_001;
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    assert!(s.mailbox.contacts.values().all(|c| c.display_name != "Front desk"), "{:?}", s.mailbox.contacts);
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

#[test]
fn a_public_events_lost_category_is_not_queued_to_go_up() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
    s.mailbox.event_mut(event).unwrap().categories = vec!["Blue".into()];
    let mut again = result(account, None, true);
    again.events[0].has_categories = true;
    apply_browse(&mut s, again);
    assert!(s.mailbox.event_changes.is_empty(), "{:?}", s.mailbox.event_changes);
}

#[test]
fn a_number_two_damaged_calendars_shared_is_given_to_neither() {
    let (mut s, _) = session();
    // (The last number in range comes first: the next one given out would be the shared one.)
    let max: u64 = 1 << 53;
    let bad = max + 1;
    for name in ["One", "Two"] {
        s.mailbox.calendars.push(Calendar { id: bad, name: name.into(), ..Default::default() });
    }
    s.mailbox.events.insert(880, std::sync::Arc::new(mailcraft_model::Event { id: 880, calendar: bad, title: "Whose".into(), ..Default::default() }));
    let mut file = serde_json::to_value(&s.mailbox).unwrap();
    file["nextId"] = serde_json::json!(max);
    s.mailbox = serde_json::from_value(file).unwrap();
    s.mailbox.repair();
    assert!(s.mailbox.calendars.iter().all(|c| c.id != bad), "{:?}", s.mailbox.calendars);
    let event = s.mailbox.events.values().find(|e| e.title == "Whose").expect("kept");
    assert!(s.mailbox.calendars.iter().any(|c| c.id == event.calendar && c.name != "One" && c.name != "Two"), "{event:?}");
}

#[test]
fn events_of_a_number_only_stale_public_calendars_shared_go_with_them() {
    let (mut s, account) = session();
    let bad: u64 = (1 << 53) + 11;
    for name in ["Old one", "Old two"] {
        s.mailbox.calendars.push(Calendar {
            id: bad,
            name: name.into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            origin: Origin { account, id: name.into(), ..Default::default() },
            ..Default::default()
        });
    }
    // (The cached copy carries the server's name — a mirror item that lost only its account
    // goes with the mirror; an appointment with no remote identity at all is the mailbox's own
    // work and the orphan pass re-homes it instead (#1270 review round 26).)
    s.mailbox.events.insert(
        880,
        std::sync::Arc::new(mailcraft_model::Event {
            id: 880,
            calendar: bad,
            title: "Stale".into(),
            origin: Origin { id: "stale-1".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.mailbox.repair();
    assert!(s.mailbox.events.values().all(|e| e.title != "Stale"), "{:?}", s.mailbox.events);
}

#[test]
fn two_accounts_alike_in_address_label_and_host_are_told_apart_by_number() {
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.id = 0;
    twin.opened_public = listing();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let asked = |id: u64| crate::cmd::public_folders::described(&s, "publicFolders.close", &json!({"account": id, "id": "pf-holidays"}));
    assert!(asked(account).contains(&format!("number {account}")), "{}", asked(account));
    assert_ne!(asked(account), asked(other));
}

#[test]
fn an_item_of_a_public_calendar_is_not_forwarded_through_the_server() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
    let refused = s.run("calendar.forward", &json!({"id": event, "to": ["bo@example.org"], "send": true}));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("public folder")), "{refused:?}");
    // (The form's button runs the command with the item alone — the dialog that would ask for
    // people stays shut for a public item. The refusal must say the reason, not ask for people
    // no people could ever satisfy (#1270 review).)
    let bare = s.run("calendar.forward", &json!({"id": event}));
    assert!(bare.as_ref().is_err_and(|e| e.to_string().contains("public folder")), "{bare:?}");
    assert!(s.mailbox.event_changes.is_empty());
}

/// The appointment a file brought in whose account number is gone sits on the mirror all the
/// same: the mirror's own row says what the calendar is, and the command must refuse what the
/// dialog refuses — a missing keeper is no way past the read-only folder (#1270 review).
#[test]
fn a_loaded_item_without_its_account_is_still_not_forwarded_from_a_public_calendar() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
    let messages = s.mailbox.messages.len();
    std::sync::Arc::make_mut(s.mailbox.events.get_mut(&event).unwrap()).origin.account = 999;
    let refused = s.run("calendar.forward", &json!({"id": event, "to": ["bo@example.org"], "send": true}));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("public folder")), "{refused:?}");
    assert_eq!(s.mailbox.messages.len(), messages, "and no mail with the item went into the mailbox");
}

#[test]
fn a_list_without_a_main_calendar_takes_no_calendar_under_an_address_books_id() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let mut odd = result(account, None, false);
    if let Some(list) = &mut odd.calendars {
        list.calendars = vec![RemoteCalendar { id: "pf-phones".into(), group: "Public Folders".into(), rights: Rights::Read, ..Default::default() }];
    }
    odd.contacts.clear();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &odd).unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-phones"), "{:?}", s.mailbox.calendars);
}

#[test]
fn undo_adds_no_public_calendar_past_the_mailboxs_limit() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let mut out = s.mailbox.clone();
    while out.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + out.calendars.len() as u64;
        out.calendars.push(Calendar { id, ..Default::default() });
    }
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert_eq!(out.calendars.len(), crate::cmd::remote::MAX_CALENDARS);
    // One a sync removed meanwhile gives up its place.
    out.calendars[7].origin = Origin { account, id: "gone".into(), ..Default::default() };
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert_eq!(out.calendars.len(), crate::cmd::remote::MAX_CALENDARS);
    assert!(out.calendars.iter().any(|c| c.origin.id == "pf-holidays"));
}

#[test]
fn the_undo_preview_names_a_public_event_a_full_calendar_table_has_no_place_for() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    now.events.insert(880, std::sync::Arc::new(mailcraft_model::Event { id: 880, calendar: 5_000, ..Default::default() }));
    assert!(!crate::undo::event_as_then(&then, &Default::default(), &now, 880), "kept while there is room");
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    assert!(crate::undo::event_as_then(&then, &Default::default(), &now, 880), "and named when there is none");
}

#[test]
fn a_list_of_public_calendars_alone_tidies_no_local_calendar_away() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.mailbox.calendars.push(Calendar { id: 4_242, name: "Calendar".into(), ..Default::default() });
    let mut only = result(account, None, true);
    if let Some(list) = &mut only.calendars {
        list.calendars.retain(|c| !c.main);
    }
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &only).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 4_242), "{:?}", s.mailbox.calendars);
}

#[test]
fn a_rename_in_the_part_of_a_name_that_is_not_shown_still_ends_the_yes() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let name = |middle: &str| format!("Team / {}{middle}{}", "a".repeat(115), "b".repeat(30));
    let found = |middle: &str| vec![PublicFolder { id: "pf-holidays".into(), name: name(middle), kind: PublicFolderKind::Calendar }];
    apply_browse(&mut s, result(account, Some(found("X")), false));
    let params = json!({"account": account, "id": "pf-holidays"});
    let what = crate::agent::describe(&s, "publicFolders.open", &params);
    let shown = crate::agent::bind::Shown::new(&s, "publicFolders.open", &params, &what).unwrap();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(found("Y")), false));
    assert_eq!(crate::agent::describe(&s, "publicFolders.open", &params), what, "the question reads the same");
    assert!(shown.check(&s, "publicFolders.open", &params).is_err_and(|e| e.contains("has changed")));
}

#[test]
fn events_stay_when_one_of_two_accounts_with_one_number_shows_the_folder() {
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.opened_public = Vec::new();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    s.mailbox.accounts.push(twin);
    let bad: u64 = (1 << 53) + 13;
    for id in ["pf-holidays", "pf-old"] {
        s.mailbox.calendars.push(Calendar {
            id: bad,
            group: mailcraft_model::PUBLIC_GROUP.into(),
            origin: Origin { account, id: id.into(), ..Default::default() },
            ..Default::default()
        });
    }
    s.mailbox.events.insert(881, std::sync::Arc::new(mailcraft_model::Event { id: 881, calendar: bad, title: "Kept".into(), ..Default::default() }));
    s.mailbox.repair();
    assert!(s.mailbox.events.values().any(|e| e.title == "Kept"), "{:?}", s.mailbox.events);
}

#[test]
fn undoing_a_close_on_a_full_table_does_not_give_up_the_reopened_calendar_for_another() {
    let (mut s, account) = session();
    let public = |id: u64, remote: &str| Calendar {
        id,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: remote.into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.account_mut(account).unwrap().opened_public =
        ["pf-a", "pf-b"].map(|id| PublicFolder { id: id.into(), name: id.into(), kind: PublicFolderKind::Calendar }).into();
    let mut then = s.mailbox.clone();
    then.calendars.push(public(5_000, "pf-a"));
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    now.calendars.push(public(5_001, "pf-b"));
    assert!(crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).is_empty());
    crate::cmd::public_folders::run_public_stay(&mut then, &now, &crate::undo::Touched::default());
    assert!(then.calendars.iter().any(|c| c.origin.id == "pf-a"));
}

/// A full table makes a calendar a sync removed give up its place — but not when the step being
/// undone is the one that took its events away: its undo puts those events back, and they would
/// sit on a calendar that isn't there. Without a safe place to make, the public calendar waits
/// for a later run instead (#1270 review).
#[test]
fn undo_does_not_evict_the_calendar_whose_events_it_puts_back() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut out = s.mailbox.clone();
    // (The calendar a sync removed since the snapshot, with its event — and the step being
    // undone is the one that took that event away.)
    out.calendars.push(Calendar {
        id: 5_010,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-gone".into(), ..Default::default() },
        ..Default::default()
    });
    out.events.insert(890, std::sync::Arc::new(mailcraft_model::Event { id: 890, calendar: 5_010, ..Default::default() }));
    while out.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + out.calendars.len() as u64;
        out.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    while now.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + now.calendars.len() as u64;
        now.calendars.push(Calendar { id, ..Default::default() });
    }
    let touched = crate::undo::Touched::with_events(&[890]);
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &touched);
    assert!(out.calendars.iter().any(|c| c.id == 5_010), "the calendar whose event the undo puts back keeps its place");
    assert!(out.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "without a safe place the public calendar waits");
    assert_eq!(out.calendars.len(), crate::cmd::remote::MAX_CALENDARS, "the cap stands");
    // (Meanwhile a removal the step never touched gives up its place, and the calendar comes in.)
    out.calendars[7].origin = Origin { account, id: "gone".into(), ..Default::default() };
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &touched);
    assert!(out.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "and with a safe place it comes in");
}

/// The same protection for a calendar the step took away that cached no appointments: it holds
/// no touched event, yet the undo brings the calendar back just the same, and it may not be the
/// one to give up its place for a mirror that comes with the undo (#1270 review).
#[test]
fn undo_does_not_evict_the_empty_calendar_it_puts_back() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut out = s.mailbox.clone();
    // (The calendar the step being undone took away — a shown folder the account no longer has,
    // cached without a single appointment.)
    out.calendars.push(Calendar {
        id: 5_010,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-gone".into(), ..Default::default() },
        ..Default::default()
    });
    while out.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + out.calendars.len() as u64;
        out.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    while now.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + now.calendars.len() as u64;
        now.calendars.push(Calendar { id, ..Default::default() });
    }
    let touched = crate::undo::Touched::with_calendars(&[(account, "pf-gone")]);
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &touched);
    assert!(out.calendars.iter().any(|c| c.id == 5_010), "the empty calendar the undo puts back keeps its place");
    assert!(out.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "without a safe place the public calendar waits");
    // (A removal the step never took gives up its place, and the mirror comes in.)
    out.calendars[7].origin = Origin { account, id: "gone".into(), ..Default::default() };
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &touched);
    assert!(out.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "and with a safe place it comes in");
}

/// A server's calendars a sync removed since the snapshot give up their places before the mirror
/// does: the snapshot's table is full, the sync freed two places and three subscriptions took
/// them, and the undo — which keeps the subscriptions — still fits the table (#1270 review).
#[test]
fn an_undo_that_overfills_the_table_first_drops_what_the_server_removed() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    then.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    for n in 0..2 {
        then.calendars.push(Calendar {
            id: 4_000 + n,
            origin: Origin { account, id: format!("sec-{n}"), ..Default::default() },
            ..Default::default()
        });
    }
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    // (Now: the pick was closed, the sync removed the two server calendars, and three
    // subscriptions came.)
    let mut now = then.clone();
    now.account_mut(account).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 5_000 && !c.origin.id.starts_with("sec-"));
    for n in 0..3 {
        now.calendars.push(Calendar {
            id: 6_000 + n,
            subscription: Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() }),
            ..Default::default()
        });
    }
    assert!(now.calendars.len() <= crate::cmd::remote::MAX_CALENDARS, "the live table fits");
    let (back, _) = crate::undo::keep_in_step(then, &crate::undo::Touched::default(), &now, mailcraft_i18n::Lang::English);
    assert!(back.calendars.len() <= crate::cmd::remote::MAX_CALENDARS, "the undo's table fits: {}", back.calendars.len());
    assert!(back.calendars.iter().all(|c| !c.origin.id.starts_with("sec-")), "the calendars the server removed stay removed");
}

/// An appointment not sent yet on a calendar the server removed since the snapshot is kept on this
/// computer when an undo needs the calendar's place, for a subscription that came since or for a
/// public folder's calendar read since: the clock moved, so the undo doesn't take the copy the
/// download had kept. With no calendar here to keep it in, or only one under a public calendar's
/// number, the calendar stays instead. Either way the deletion of the original it was moved from
/// still waits (CodeRabbit on #3243 and #3184).
#[test]
fn an_undo_that_takes_a_removed_calendars_place_keeps_what_was_not_sent_from_it() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    // (`refused`: the server wouldn't make it and there was no calendar to keep it in, so nothing
    // waits for it any more (CodeRabbit on #3243).)
    let cases = [(true, 1), (false, 1), (true, 0), (false, 0), (true, 2), (false, 2)];
    for ((subscribed, here), refused) in cases.into_iter().flat_map(|case| [(case, false), (case, true)]) {
        // (The rows under the number of the one calendar here: with a second, a public folder's.)
        let home = here == 1;
        let (mut s, account) = session();
        s.mailbox.calendars.clear();
        s.mailbox.account_mut(account).unwrap().opened_public = listing();
        let remote = |id: u64, name: &str| Calendar {
            id,
            origin: Origin { account, id: name.into(), ..Default::default() },
            rights: Rights::Edit,
            ..Default::default()
        };
        let mut then = s.mailbox.clone();
        then.zone = "Europe/Berlin".into();
        then.calendars.push(remote(4_000, "gone"));
        if here > 0 {
            then.calendars.push(Calendar { id: 4_001, name: "Here".into(), ..Default::default() });
        }
        if here > 1 {
            then.calendars.push(Calendar { group: mailcraft_model::PUBLIC_GROUP.into(), ..remote(4_001, "pf-other") });
        }
        while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
            let id = 1_000 + then.calendars.len() as u64;
            then.calendars.push(remote(id, &format!("own-{id}")));
        }
        let origin = Origin { account, ..Default::default() };
        then.events.insert(900, std::sync::Arc::new(Event { id: 900, calendar: 4_000, title: "Not sent".into(), origin, ..Default::default() }));
        then.event_changes.push(EventChange { account, kind: EventChangeKind::Create, event: 900, token: "t-900".into(), ..Default::default() });
        then.event_changes.push(EventChange { account, kind: EventChangeKind::Delete, event: 900, remote: "original".into(), ..Default::default() });
        if refused {
            then.event_changes.clear();
        }
        // (Now: a download removed the calendar, and something else came in its place.)
        let mut now = then.clone();
        now.zone = "America/New_York".into();
        now.calendars.retain(|c| c.id != 4_000);
        now.event_changes.clear();
        now.events.clear();
        // (With something the download brought: times by this clock.)
        let brought = Event { id: 901, calendar: 1_005, title: "Brought".into(), ..Default::default() };
        now.events.insert(901, std::sync::Arc::new(brought));
        now.calendars.push(if subscribed {
            let subscription = Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() });
            Calendar { id: 6_000, subscription, ..Default::default() }
        } else {
            Calendar { group: mailcraft_model::PUBLIC_GROUP.into(), ..remote(6_000, "pf-holidays") }
        });
        let (back, _) = crate::undo::keep_in_step(then, &crate::undo::Touched::default(), &now, mailcraft_i18n::Lang::English);
        let case = format!("subscribed {subscribed}, {here} under the number, refused {refused}");
        let kept = back.event(900).unwrap_or_else(|| panic!("the appointment is gone: {case}"));
        assert_eq!(kept.calendar, if home { 4_001 } else { 4_000 }, "{case}");
        assert!(back.calendars.iter().any(|c| c.id == kept.calendar), "it is in a calendar that is here: {case}");
        let waits = |kind: EventChangeKind| back.event_changes.iter().any(|c| c.kind == kind);
        assert_eq!(waits(EventChangeKind::Create), !home && !refused, "one kept here waits for no server: {case}");
        assert_eq!(waits(EventChangeKind::Delete), !refused, "the original still goes: {case}");
        assert_eq!(kept.origin.is_local(), home, "{case}");
        assert_eq!(back.calendars.iter().any(|c| c.id == 6_000), subscribed || home, "what came since has the place where one was made: {case}");
    }
}

/// The retention prediction sees the same protection: a calendar the step removed gives up no
/// room, so a mirror downloaded since the step is not predicted to keep its appointments when
/// the undo leaves it no table slot. Predicting it in would have the preview say the
/// appointments stay while the merge drops them (#1270 review).
#[test]
fn the_retention_prediction_gives_up_no_room_for_the_removal_being_undone() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    // (The step being undone took this public calendar and its one appointment away.)
    then.calendars.push(Calendar {
        id: 5_010,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-gone".into(), ..Default::default() },
        ..Default::default()
    });
    then.events.insert(891, std::sync::Arc::new(mailcraft_model::Event { id: 891, calendar: 5_010, ..Default::default() }));
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    // (A run between downloaded the shown folder's calendar, appointment included.)
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    now.events.insert(892, std::sync::Arc::new(mailcraft_model::Event { id: 892, calendar: 5_000, ..Default::default() }));
    let touched = crate::undo::Touched::with_events(&[891]);
    // (Counting the removal's place as free would hand the downloaded calendar the one slot the
    // undo needs for itself — and the preview would promise its appointments stay.)
    assert!(crate::cmd::public_folders::staying_calendars(&then, &now, &touched).is_empty());
    // (The very step's events being restored are what makes the calendar stand; a step that
    // touched nothing lets it give up its place, as any sync removal does.)
    assert_eq!(crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).len(), 1);
}

/// A removed calendar under a number another row shares frees no place: the eviction takes
/// nothing under a shared number, so the prediction must not count the slot either (#1270
/// review).
#[test]
fn a_removed_calendar_under_a_shared_number_frees_no_place() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    // (A sync removed `gone` since; `Sharer` holds its local number and stays.)
    then.calendars.push(Calendar { id: 777, origin: Origin { account, id: "gone".into(), ..Default::default() }, ..Default::default() });
    then.calendars.push(Calendar { id: 777, name: "Sharer".into(), ..Default::default() });
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    assert!(
        crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).is_empty(),
        "the shared number frees no slot, so the public calendar waits"
    );
    // (The same removal under a number of its own does give its place up.)
    for c in then.calendars.iter_mut().filter(|c| c.name == "Sharer") {
        c.id = 778;
    }
    assert_eq!(crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).len(), 1);
}

/// The pick of a public folder comes back with an undo of its close even when the subscriptions
/// that came since the step filled the calendar table: the pick costs no table slot, the cached
/// calendar gives up its place to them, and the owner hears that the calendar came back without
/// its appointments — a later send and receive reads it again (#1270 review).
#[test]
fn undoing_a_close_over_a_full_calendar_table_lets_the_mirror_wait_and_says_so() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (Subscriptions that came after the close filled the table to its cap: the restored mirror
    // would be one over.)
    while s.mailbox.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, subscription: Some(Default::default()), ..Default::default() });
    }
    s.run("edit.undo", &json!({})).unwrap();
    assert!(pick_shown(&s, account, "pf-holidays"), "the pick comes back — it costs no folder slot");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "the cached calendar waits until a table slot frees");
    assert_eq!(s.mailbox.calendars.len(), crate::cmd::remote::MAX_CALENDARS, "the cap stands");
    assert!(s.mailbox.event(event).is_none(), "and no appointment sits on a calendar that isn't there");
    assert!(s.undo_said().iter().any(|l| l.contains("is waiting") && l.contains("Remove a calendar to free a slot")), "{:?}", s.undo_said());
}

/// An appointment unchanged since the snapshot goes with a public calendar the final trim leaves
/// without room — the per-event rule alone sees only the matching uid and would say it stays.
/// The per-item preview reads the trim off the same merge `undo_takes` runs, so the owner is
/// asked the undo's real question before it runs (#1270 review).
#[test]
fn the_preview_sees_the_trim_take_an_unchanged_appointment_with_the_calendar_left_without_room() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    // (A second pick, read whole before the step: its appointment changes with nothing below.
    // It stands before the pick being closed, so the trim's first shown calendar is this one.)
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-paging".into(),
        name: "Paging".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 4_500,
        name: "Paging".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-paging".into(), ..Default::default() },
        ..Default::default()
    });
    // (The appointment names its folder's server as its origin: a local one sitting on a server
    // calendar would be a stray for the settle to rehome.)
    s.mailbox.events.insert(
        901,
        std::sync::Arc::new(mailcraft_model::Event {
            id: 901,
            calendar: 4_500,
            title: "Duty".into(),
            origin: Origin { account, id: "ev-duty".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (The run that brings Holidays' calendar lists Paging too — a complete list that left a
    // shown pick out would tidy it away.)
    let mut run = result(account, None, true);
    run.calendars.as_mut().expect("the list comes").calendars.push(mailcraft_model::remote::RemoteCalendar {
        id: "pf-paging".into(),
        name: "Paging".into(),
        group: "Public Folders".into(),
        rights: mailcraft_model::Rights::Read,
        ..Default::default()
    });
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    // (Subscriptions that came after the close fill the table: the restored pick makes one too
    // many, and the trim gives up the shown calendar that stands first.)
    while s.mailbox.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, subscription: Some(Default::default()), ..Default::default() });
    }
    assert!(s.undo_removes(false, 901), "the preview sees the trim take the unchanged appointment with its calendar");
    let (_, gone) = s.undo_takes(false);
    assert!(gone.iter().any(|g| g == "event 901"), "{gone:?}");
    s.run("edit.undo", &json!({})).unwrap();
    assert!(pick_shown(&s, account, "pf-holidays"), "the closed pick comes back");
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "with its calendar whole");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-paging"), "and it is the other pick's calendar that waits");
    assert!(s.mailbox.event(901).is_none(), "its unchanged appointment with it");
    assert!(s.undo_said().iter().any(|l| l.contains("Paging")), "{:?}", s.undo_said());
}

#[test]
fn events_stay_when_the_pick_stands_after_many_copies_of_another() {
    let (mut s, account) = session();
    let pick = |id: &str| PublicFolder { id: id.into(), name: id.into(), kind: PublicFolderKind::Calendar };
    let mut picks = vec![pick("pf-copy"); 25];
    picks.push(pick("pf-late"));
    s.mailbox.account_mut(account).unwrap().opened_public = picks;
    let bad: u64 = (1 << 53) + 17;
    for id in ["pf-late", "pf-old"] {
        s.mailbox.calendars.push(Calendar {
            id: bad,
            group: mailcraft_model::PUBLIC_GROUP.into(),
            origin: Origin { account, id: id.into(), ..Default::default() },
            ..Default::default()
        });
    }
    s.mailbox.events.insert(882, std::sync::Arc::new(mailcraft_model::Event { id: 882, calendar: bad, title: "Kept".into(), ..Default::default() }));
    s.mailbox.repair();
    assert!(s.mailbox.events.values().any(|e| e.title == "Kept"), "{:?}", s.mailbox.events);
}

#[test]
fn a_subscription_the_undo_keeps_is_counted_against_the_calendar_limit() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS - 1 {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut now = s.mailbox.clone();
    now.calendars.push(Calendar {
        id: 5_000,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    assert_eq!(crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).len(), 1);
    let subscribed = Calendar { id: 5_001, subscription: Some(Default::default()), ..Default::default() };
    assert!(subscribed.is_subscribed());
    now.calendars.push(subscribed);
    assert!(crate::cmd::public_folders::staying_calendars(&then, &now, &crate::undo::Touched::default()).is_empty());
}

#[test]
fn a_slash_in_a_parent_folders_own_name_stays_with_it() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let asked = |s: &mut Session, parent: &str| {
        let name = format!("{} / {parent}/Team / {}", "x".repeat(60), "y".repeat(90));
        let found = vec![PublicFolder { id: "pf-holidays".into(), name, kind: PublicFolderKind::Calendar }];
        s.run("publicFolders.list", &json!({"account": account})).unwrap();
        apply_browse(s, result(account, Some(found), false));
        crate::agent::describe(s, "publicFolders.open", &json!({"account": account, "id": "pf-holidays"}))
    };
    let ops = asked(&mut s, "Ops");
    assert!(ops.contains("Ops/Team"), "{ops}");
    assert_ne!(ops, asked(&mut s, "Lab"));
}

#[test]
fn an_own_calendar_that_shares_a_picks_id_is_not_shown_for_it() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    s.mailbox.calendars.retain(|c| c.origin.id != "pf-holidays");
    s.mailbox.calendars.push(Calendar {
        id: 602,
        group: "My Calendars".into(),
        visible: false,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    crate::cmd::public_folders::after_run(&mut s, &result(account, None, false), &[]);
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 602 && !c.visible));
}

/// The table had no room for the calendar a run read of a shown pick: the pick comes back with
/// the undo and the calendar doesn't — that isn't quietly missing. The undo names it: its
/// appointments wait for a later read (#1270 review).
#[test]
fn a_pick_left_out_of_the_full_table_names_its_waiting_calendar() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = vec![
        PublicFolder { id: "pf-p".into(), name: "P".into(), kind: PublicFolderKind::Calendar },
        PublicFolder { id: "pf-q".into(), name: "Q".into(), kind: PublicFolderKind::Calendar },
    ];
    let public = |id: u64, remote: &str| Calendar {
        id,
        name: remote.to_owned(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: remote.into(), ..Default::default() },
        ..Default::default()
    };
    // (Both sides share one full stretch of ordinary calendars: `out` adds the mirror of the
    // first pick, `now` the one of the second — and neither leaves a place for it.)
    let mut base = s.mailbox.clone();
    while base.calendars.len() < crate::cmd::remote::MAX_CALENDARS - 1 {
        let id = 1_000 + base.calendars.len() as u64;
        base.calendars.push(Calendar { id, ..Default::default() });
    }
    let mut out = base.clone();
    out.calendars.push(public(5_010, "pf-p"));
    let mut now = base;
    now.calendars.push(public(5_000, "pf-q"));
    now.events.insert(893, std::sync::Arc::new(mailcraft_model::Event { id: 893, calendar: 5_000, ..Default::default() }));
    assert!(crate::cmd::public_folders::staying_calendars(&out, &now, &crate::undo::Touched::default()).is_empty(), "the table offers no room");
    let waiting = crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.calendars.iter().all(|c| c.origin.id != "pf-q"), "the mirror waits for a later read");
    assert_eq!(out.calendars.len(), crate::cmd::remote::MAX_CALENDARS, "the cap stands");
    assert_eq!(waiting, ["pf-q"], "the waiting pick is named, not silently empty-handed");
}
/// The same look-alike on an account that signs in through Graph: a group of that name is a
/// group like any other there, and its id colliding with one of the account's own calendars is
/// nobody's mirror claim. The download is merged, not refused whole (#1365 review).
#[test]
fn a_group_named_like_the_public_folders_on_a_microsoft_account_merges_normally() {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": "ben@example.org", "kind": "microsoft"})).unwrap();
    let account = added["id"].as_u64().unwrap();
    let id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id,
        name: "Look-alike".into(),
        group: "My Calendars".into(),
        visible: true,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ben@example.org".into(),
        calendar: "pf-holidays".into(),
        group: "Public Folders".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-1".into(), title: "Team offsite".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    let event = s.mailbox.events.values().find(|e| e.origin.account == account && e.origin.id == "ev-1").expect("the group's appointment came in");
    assert_eq!(event.calendar, id, "it merged into the calendar the server's id names");
    let own = s.mailbox.calendar(id).expect("the account's own calendar stands");
    assert_eq!(own.rights, Rights::Edit, "and stays editable: the label makes a mirror only on an account that can have one");
}

/// A picked folder the server now lists as an ordinary calendar: the mirror row must not be
/// rewritten in place — its cached appointments outside the read window would sit on a row that
/// no longer reads as a mirror and no longer leaves when the pick closes. The mirror goes, its
/// cache with it, the pick with that, and the ordinary calendar is made fresh (#1365 review).
#[test]
fn an_ordinary_descriptor_of_a_cached_mirror_s_id_evicts_the_mirror() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let mirror = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id: mirror,
        name: "Team / Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        visible: true,
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached = s
        .mailbox
        .add_event(Event { calendar: mirror, origin: Origin { account, id: "old-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-holidays".into(), name: "Holidays (shared)".into(), ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(true), "{answer}");
    let fresh =
        s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-holidays").expect("the ordinary calendar stands");
    assert_ne!(fresh.id, mirror, "the mirror row didn't become the ordinary one: {fresh:?}");
    assert_ne!(fresh.group, mailcraft_model::PUBLIC_GROUP, "the server says it's an ordinary calendar");
    assert_ne!(fresh.rights, Rights::Read, "and not a read-only mirror");
    assert!(s.mailbox.event(cached).is_none(), "the mirror's cached appointment left with the mirror");
    assert!(
        s.mailbox.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-holidays"),
        "the pick of a folder the server calls ordinary is dead"
    );
}

/// A complete list of the account's own calendars says nothing about the public folders: it may
/// not remove a mirror — least of all one an Undo restored while the run was on its way, whose
/// request was made before the pick existed. Mirrors leave by closing the pick (#1365 review).
#[test]
fn an_ordinary_list_never_removes_a_picked_mirror() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let mirror = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id: mirror,
        name: "Team / Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        visible: true,
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached = s
        .mailbox
        .add_event(Event { calendar: mirror, origin: Origin { account, id: "old-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(true), "{answer}");
    assert!(s.mailbox.calendar(mirror).is_some(), "the mirror stands through an own-inventory list");
    assert!(s.mailbox.event(cached).is_some(), "and its cached appointments with it");
}

/// A closed pick stays closed: a host payload naming the public folders that reaches the events
/// merge after the owner closed the folder must not raise its calendar and events from the dead.
/// The merge answers this on its own where the directory apply asks it of its picks (#1270
/// review).
#[test]
fn a_public_events_download_of_a_closed_folder_is_refused() {
    let (mut s, account) = session();
    // (No pick, no row: the owner closed the folder — or never opened it.)
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-closed".into(),
        group: "Public Folders".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-9".into(), title: "Late".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).is_err());
    assert!(s.mailbox.events.is_empty(), "nothing of a closed folder comes back");
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-closed"), "and no calendar for it");
    // A folder the owner has picked merges — the first read of a chosen folder arrives this way.
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let open = EventsDownload {
        calendar: "pf-holidays".into(),
        events: vec![RemoteEvent { id: "ev-9".into(), title: "Summer break".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..download
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &open, &|_| 0).unwrap();
    let mirror = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the chosen folder's calendar is made");
    assert_eq!(mirror.group, mailcraft_model::PUBLIC_GROUP);
    assert_eq!(mirror.rights, Rights::Read, "and read-only from its first moment");
}

/// A public descriptor that comes beside a main calendar keeps the read-only promise whatever
/// rights the list carries with it: the no-main filter's Read check is not the only path a
/// public descriptor takes, and an Edit stored here would let local changes queue against a
/// folder that never takes them (#1270 review).
#[test]
fn a_public_descriptor_beside_a_main_calendar_is_still_read_only() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Edit,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let public = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the public calendar stands");
    assert_eq!(public.rights, Rights::Read, "the list's Edit doesn't stick: {answer}");
    // And it holds on a later list too: the row is kept read-only, not the label's Edit.
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Edit,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let public = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the public calendar stands");
    assert_eq!(public.rights, Rights::Read, "a second Edit-carrying list doesn't lift it either");
}

/// Closing a public folder whose mirror shares its local number with an own calendar — the pair
/// a damaged file can leave and the repair can't split — forgets the mirror row only: the own
/// calendar stands with its appointments (#1365 review).
#[test]
fn closing_a_mirror_shares_its_number_with_an_own_calendar() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let shared: u64 = 500;
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let kept = s.mailbox.add_event(mailcraft_model::Event { calendar: shared, title: "Stand-up".into(), ..Default::default() }).unwrap();
    let closed = s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    assert_eq!(closed["events"], json!(0), "nothing of the own calendar leaves with the mirror");
    assert!(s.mailbox.calendars.iter().all(|c| !(c.group == "Public Folders" && c.origin.id == "pf-holidays")), "the mirror row is forgotten");
    assert!(s.mailbox.calendars.iter().any(|c| c.id == shared && c.name == "Work"), "the own calendar sharing the number stands");
    assert!(s.mailbox.event(kept).is_some(), "and its appointment with it");
}

/// Closing a mirror whose local number a calendar of another account shares — a pair a damaged
/// file can leave — still forgets the mirror's own appointments: the survivor names a different
/// account, so they can't be its own, and keeping them would strand them on a calendar that no
/// longer reads as their mirror. An event naming no account can't be shown to be the mirror's
/// and stays, as does the other account's appointment (#1270 review).
#[test]
fn closing_a_mirror_lets_its_own_events_leave_a_number_another_account_holds() {
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let shared: u64 = 500;
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account: other, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let mine = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: shared,
            origin: Origin { account, id: "pf-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let theirs = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: shared,
            origin: Origin { account: other, id: "work-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let unmarked = s.mailbox.add_event(mailcraft_model::Event { calendar: shared, ..Default::default() }).unwrap();
    let closed = s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    assert_eq!(closed["events"], json!(1), "the mirror's own appointment leaves with it");
    assert!(s.mailbox.event(mine).is_none());
    assert!(s.mailbox.event(theirs).is_some(), "the other account's appointment is not the mirror's to forget");
    assert!(s.mailbox.event(unmarked).is_some(), "an event naming no account can't be shown to be the mirror's and stays");
    assert!(s.mailbox.calendars.iter().any(|c| c.id == shared && c.origin.account == other), "the other account's calendar stands");
}

/// A damaged file can leave an own calendar sharing the mirror's local number. Rights applied to
/// the first row carrying that number would make the own calendar read-only (#1270 review) — and
/// appointments merged under the shared number would take the editable calendar's rights (#1270
/// round 13): the read is refused whole, and neither row changes.
#[test]
fn a_public_read_under_a_shared_number_is_refused_and_changes_no_rights() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-new".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let shared: u64 = 500;
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        origin: Origin { account, id: "pf-new".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    // (A mirror that shares its number with an editable calendar takes no appointments from a
    // read: the rights check and the edits find the first row of the number, and the promise on
    // the mirror's own row would not reach them (#1270 round 13). The refusal changes nothing,
    // so the editable calendar keeps its rights.)
    let refused = crate::cmd::remote::merge_events(
        &mut s.mailbox,
        &EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-new".into(),
            group: "Public Folders".into(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: Vec::new(),
            ..Default::default()
        },
        &|_| 0,
    );
    assert!(refused.is_err(), "the read of a mirror under a shared number is refused");
    let work = s.mailbox.calendars.iter().find(|c| c.origin.id == "own-work").expect("the own calendar stands");
    assert_eq!(work.rights, Rights::Edit, "the own calendar sharing the number keeps its rights");
    let mirror = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-new").expect("the mirror stands");
    assert_eq!(mirror.rights, Rights::Edit, "and nothing was changed on the mirror either");
}

/// A closed public folder doesn't rise from a directory list: the owner closes the pick while a
/// read is on the way, and a list naming the folder must not raise the mirror the close just
/// emptied — the events merge refuses the same payload, and the list is refused before its
/// descriptors are ever read (#1270 review).
#[test]
fn a_closed_public_folder_is_refused_before_its_descriptors_are_read() {
    let (mut s, account) = session();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Read,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(false), "a refused descriptor leaves the list not taken whole");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "the folder the owner doesn't have shown isn't made");
}

/// Events for a closed public folder aren't let through by a mirror row that still stands
/// either: the owner closed the folder while its read was on the way, and merging on the
/// strength of the row alone would refill the calendar the close just emptied (#1270 review).
#[test]
fn events_for_a_closed_public_folder_are_refused_though_its_row_still_stands() {
    let (mut s, account) = session();
    s.mailbox.calendars.push(Calendar {
        id: 501,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let refused = crate::cmd::remote::merge_events(
        &mut s.mailbox,
        &EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            group: "Public Folders".into(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent {
                id: "ev-1".into(),
                title: "Summer break".into(),
                start: 1_782_892_800,
                end: 1_782_896_400,
                ..Default::default()
            }],
            ..Default::default()
        },
        &|_| 0,
    );
    assert!(refused.is_err(), "no pick, no merge — a standing row is no substitute");
}

/// A list that calls a picked folder an ordinary calendar while its mirror can't be closed —
/// an appointment made here stands on it, and there is no room for a calendar to keep it — isn't
/// taken whole (CodeRabbit on #3184).
#[test]
fn a_mirror_that_cant_be_closed_leaves_the_list_incomplete() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-x".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.clear();
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    while s.mailbox.calendars.len() <= crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, subscription: Some(Default::default()), ..Default::default() });
    }
    let made = s.mailbox.add_event(mailcraft_model::Event { calendar: 500, title: "Mine".into(), ..Default::default() }).unwrap();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-x".into(), name: "Team".into(), rights: Rights::Edit, ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(answer["complete"], json!(false), "{answer}");
    assert!(answer["skipped"].as_u64().is_some_and(|n| n > 0), "{answer}");
    assert!(pick_shown(&s, account, "pf-x"), "the pick waits");
    assert_eq!(s.mailbox.event(made).map(|e| e.calendar), Some(500), "and the appointment with it");
}

/// A list that calls a formerly public folder an ordinary calendar replaces the mirror by its
/// server identity, as closing the pick would: an own calendar sharing the mirror's local number
/// keeps its row, its appointment and its unsent edit — the old removal by local id alone took
/// all of that down with the mirror (#1270 review).
#[test]
fn a_mirror_turning_ordinary_takes_only_itself_and_its_own_events() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-x".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let shared: u64 = 500;
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    let kept = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: shared,
            title: "Stand-up".into(),
            origin: Origin { account, id: "work-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.event_changes.push(mailcraft_model::remote::EventChange {
        account,
        kind: mailcraft_model::remote::EventChangeKind::Update,
        event: kept,
        remote: "work-1".into(),
        base: Some(Box::new(mailcraft_model::Event { id: kept, calendar: shared, ..Default::default() })),
        ..Default::default()
    });
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: false,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-x".into(), name: "Team / Holidays".into(), rights: Rights::Edit, ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| !(c.group == "Public Folders" && c.origin.id == "pf-x")), "the mirror row is gone");
    let work = s.mailbox.calendars.iter().find(|c| c.origin.id == "own-work").expect("the own calendar sharing the number stands");
    assert_eq!(work.rights, Rights::Edit, "with its rights");
    assert!(s.mailbox.event(kept).is_some(), "and its appointment");
    assert!(s.mailbox.event_changes.iter().any(|c| c.event == kept), "and its queued edit");
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-x" && c.group != "Public Folders"), "the ordinary calendar is made fresh");
    assert!(s.mailbox.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "the dead pick goes too");
}

/// A payload that leaves the group out is a public download too when the stored row it would
/// merge into is a mirror: the pick stays the whole question, and with the pick open the same
/// payload merges and the row keeps its read-only promise (#1270 review).
#[test]
fn events_that_leave_the_group_out_answer_to_the_stored_mirror_and_its_pick() {
    let (mut s, account) = session();
    s.mailbox.calendars.push(Calendar {
        id: 502,
        name: "Team / Holidays".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let refused = crate::cmd::remote::merge_events(
        &mut s.mailbox,
        &EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            group: String::new(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent {
                id: "ev-1".into(),
                title: "Summer break".into(),
                start: 1_782_892_800,
                end: 1_782_896_400,
                ..Default::default()
            }],
            ..Default::default()
        },
        &|_| 0,
    );
    assert!(refused.is_err(), "the stored mirror asks the pick question even when the payload leaves the group out");
    assert!(s.mailbox.events.values().all(|e| e.origin.id != "ev-1"), "and nothing was merged");
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let merged = crate::cmd::remote::merge_events(
        &mut s.mailbox,
        &EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            group: String::new(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent {
                id: "ev-1".into(),
                title: "Summer break".into(),
                start: 1_782_892_800,
                end: 1_782_896_400,
                ..Default::default()
            }],
            ..Default::default()
        },
        &|_| 0,
    );
    assert!(merged.is_ok(), "with the pick open the same group-less payload merges");
    assert_eq!(
        s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").map(|c| c.rights),
        Some(Rights::Read),
        "and the mirror stays read-only"
    );
}

/// A saved deletion of a mirror whose number an editable calendar of another account shares goes
/// with the close: kept, it would go up under the sharer's editable rights once the mirror's
/// read-only row is gone — while the sharer's own deletion stays queued (#1365 review).
#[test]
fn closing_a_mirror_takes_its_own_saved_deletion_when_a_number_is_shared() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-del".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-del".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: Origin { account: other, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Delete,
        event: 999,
        base: Some(Box::new(Event {
            id: 999,
            calendar: 40,
            origin: Origin { account, id: "ev-gone".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    s.mailbox.event_changes.push(EventChange {
        account: other,
        kind: EventChangeKind::Delete,
        event: 998,
        base: Some(Box::new(Event {
            id: 998,
            calendar: 40,
            origin: Origin { account: other, id: "ev-own".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    crate::cmd::public_folders::forget(&mut s.mailbox, account, "pf-del").unwrap();
    assert!(s.mailbox.event_changes.iter().all(|c| c.event != 999), "the mirror's own deletion goes with it, not into the upload");
    assert!(s.mailbox.event_changes.iter().any(|c| c.event == 998), "Bob's own deletion stays queued");
}

/// Closing a public book keeps a contact whose origin names another account and puts it in that
/// account's own contacts folder; the book's own leave with it, and one no server named stays here
/// (#1270, #1365 reviews).
#[test]
fn closing_a_public_book_rehomes_a_foreign_contact() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::ContactFolder;
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-book".into(),
        name: "Phones".into(),
        kind: PublicFolderKind::Contacts,
    });
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let own = s.mailbox.add_contact(Contact { folder: 60, origin: Origin { account, id: "c-a".into(), ..Default::default() }, ..Default::default() });
    let foreign = s.mailbox.add_contact(Contact {
        folder: 60,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    let unmarked = s.mailbox.add_contact(Contact { folder: 60, origin: Origin { id: "c-u".into(), ..Default::default() }, ..Default::default() });
    // (No server named these two: they were made here, and nothing would bring them back.)
    let made = s.mailbox.add_contact(Contact { folder: 60, ..Default::default() });
    let waiting = s.mailbox.add_contact(Contact { folder: 60, origin: Origin { account, ..Default::default() }, ..Default::default() });
    let (_, went, _) = crate::cmd::public_folders::forget(&mut s.mailbox, account, "pf-book").unwrap();
    assert_eq!(went, 2);
    for id in [made, waiting] {
        assert_eq!(s.mailbox.contact(id).map(|c| (c.folder, c.origin.account)), Some((0, 0)), "it stays, on this computer");
    }
    let main = s.mailbox.ensure_main_contact_folder(other).unwrap();
    assert!(s.mailbox.contact(own).is_none(), "the book's own contact goes");
    assert!(s.mailbox.contact(unmarked).is_none(), "and the unmarked one, whose folder link is unambiguous");
    let kept = s.mailbox.contact(foreign).expect("Bob's contact is not a row of Ada's book");
    assert_eq!(kept.folder, main, "it lives in Bob's own contacts folder now");
}

/// Close after a repair over a file that held two folders under one local id: Ada's picked public
/// book and Bob's own contacts folder. The repair hands the number to the ordinary row — the
/// mirror has its pick to rebuild it, the ordinary book nothing — and the mirror's cached rows
/// go with it; closing the pick afterwards finds no row of its own and takes nothing from the
/// book that stands under the number now: not Bob's contact, and not the unmarked one either,
/// which a standing book claims whatever number it wears (#1365 review, #1270 review round 23).
#[test]
fn closing_a_repaired_book_leaves_the_ordinary_book_that_took_its_number() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-book".into(),
        name: "Phones".into(),
        kind: PublicFolderKind::Contacts,
    });
    // (The file's collision: one local id, Ada's picked public book and Bob's own contacts
    // folder.)
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account: other, name: "Bob's people".into(), ..Default::default() });
    let own = s.mailbox.add_contact(Contact { folder: 60, origin: Origin { account, id: "c-a".into(), ..Default::default() }, ..Default::default() });
    let foreign = s.mailbox.add_contact(Contact {
        folder: 60,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    let unmarked = s.mailbox.add_contact(Contact { folder: 60, ..Default::default() });
    // (The repair first: the shared number goes to the ordinary book — the mirror rebuilds from
    // its standing pick and the ordinary book has nothing to rebuild it — with the mirror's
    // cached rows; the close runs on what that left.)
    s.mailbox.repair();
    let row = s.mailbox.contact_folders.iter().find(|f| f.id == 60).expect("one book stands under the number");
    assert_ne!(row.owner, FolderOwner::Public, "the ordinary book took the number from the mirror");
    assert_eq!(row.account, other, "the book standing under the number is Bob's own");
    crate::cmd::public_folders::forget(&mut s.mailbox, account, "pf-book").unwrap();
    assert!(s.mailbox.contact(own).is_none(), "the mirror's cached row went with its book in the repair");
    assert!(s.mailbox.contact(unmarked).is_some(), "the unmarked one stands where a standing book claims it");
    let kept = s.mailbox.contact(foreign).expect("Bob's contact stands in his own book, not a row of Ada's");
    assert_eq!(kept.folder, 60, "it never left Bob's book");
    assert!(
        s.mailbox.contact_folders.iter().all(|f| !(f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-book")),
        "the mirror's row is the one that went"
    );
}

/// Undoing a close while there is room restores the book and brings the rehomed foreign contact
/// back into it. Redoing that close would rehome it again, not lose it: the redo snapshot holds
/// it in its own account's main folder, and a snapshot that keeps a contact removes nothing.
/// The book's own contacts, which the snapshot lacks, are still reported as gone (#1270 review).
#[test]
fn redoing_a_close_rehomes_a_foreign_contact_and_reports_only_its_own_ones_gone() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let book = s
        .mailbox
        .contact_folders
        .iter()
        .find(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones")
        .map(|f| f.id)
        .expect("the book came down");
    let own = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").unwrap().id;
    let foreign = s.mailbox.add_contact(Contact {
        folder: book,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let main = s.mailbox.ensure_main_contact_folder(other).unwrap();
    assert_eq!(s.mailbox.contact(foreign).unwrap().folder, main, "the close gave it Bob's main folder");
    // (Undo with room for the book: the snapshot comes back whole, the foreign contact with it.)
    s.run("edit.undo", &json!({})).unwrap();
    assert!(pick_shown(&s, account, "pf-phones"), "the pick comes back");
    assert_eq!(s.mailbox.contact(foreign).map(|c| c.folder), Some(book), "and it sits in the book again");
    // (The redo direction is what the owner is asked about before pressing: redoing the close
    // rehomes the foreign contact once more — it takes away only the book's own.)
    assert!(s.undo_removes(true, own), "the book's own contact is one the redo takes");
    assert!(!s.undo_removes(true, foreign), "Bob's contact is rehomed, not lost: the redo snapshot keeps it");
}

/// Undoing a close must not raise a foreign contact a sync took away in the meantime: the
/// reopened book is read-only and its account's server is not the one that had the card, so
/// the undo there is no answer for its absence — only the book's own contacts come back with
/// it (#1270 review round 29).
#[test]
fn undoing_a_close_leaves_gone_the_foreign_contact_the_sync_took_away() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let book = s
        .mailbox
        .contact_folders
        .iter()
        .find(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones")
        .map(|f| f.id)
        .expect("the book came down");
    let foreign = s.mailbox.add_contact(Contact {
        folder: book,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let main = s.mailbox.ensure_main_contact_folder(other).unwrap();
    assert_eq!(s.mailbox.contact(foreign).unwrap().folder, main, "the close gave it Bob's main folder");
    // (The sync between: Bob's server answered that it no longer has the card.)
    s.mailbox.remove_contact(foreign).unwrap();
    s.mailbox_changed();
    s.run("edit.undo", &json!({})).unwrap();
    assert!(pick_shown(&s, account, "pf-phones"), "the book comes back");
    assert!(s.mailbox.contact(foreign).is_none(), "and Bob's gone contact stays gone");
    assert!(s.mailbox.contact_changes.iter().all(|c| c.contact != foreign), "and nothing waits for Bob's server: {:?}", s.mailbox.contact_changes);
}

/// A change waiting for a foreign contact keeps the account that owns its server and stays
/// sendable through an undo of the close: rebuilt against the reopened read-only book it could
/// only be dropped — the local card would show the edit while Bob's server never hears of it
/// (#1270 review round 29).
#[test]
fn undoing_a_close_keeps_a_foreign_contact_s_pending_change_on_its_own_account() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let book = s
        .mailbox
        .contact_folders
        .iter()
        .find(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones")
        .map(|f| f.id)
        .expect("the book came down");
    let foreign = s.mailbox.add_contact(Contact {
        folder: book,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let main = s.mailbox.ensure_main_contact_folder(other).unwrap();
    // (An edit that waits to go up, made where the close put the card: Bob's own book. Noted
    // directly — as a step it would stand between this mailbox and the close to undo.)
    let before = s.mailbox.contact(foreign).unwrap().clone();
    s.mailbox.contact_mut(foreign).unwrap().last = "Marsh".into();
    crate::cmd::contacts_remote::note_contact(&mut s.mailbox, foreign, Some(before)).unwrap();
    s.mailbox_changed();
    assert!(
        s.mailbox.contact_changes.iter().any(|c| c.contact == foreign && c.account == other),
        "the change waits on Bob's account: {:?}",
        s.mailbox.contact_changes
    );
    s.run("edit.undo", &json!({})).unwrap();
    let note = s.mailbox.contact_changes.iter().find(|c| c.contact == foreign).expect("the waiting change stands through the undo");
    assert_eq!(note.account, other, "…under the account whose server has the card");
    assert_eq!(s.mailbox.contact(foreign).map(|c| c.folder), Some(main), "…in a book it can be sent from");
    assert_eq!(s.mailbox.contact(foreign).map(|c| c.last.as_str()), Some("Marsh"), "…showing what the server is to be told");
}

/// A sync that turned a picked folder into an ordinary calendar did it outside any undo step:
/// undoing an unrelated edit must not raise the mirror and its pick over the ordinary row —
/// while an undo of the close itself, with no ordinary row against it, restores untouched
/// (#1270 review).
#[test]
fn staying_public_caches_leave_a_flipped_folder_alone() {
    use mailcraft_model::{AccountKind, Event, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let ev =
        base.add_event(Event { calendar: 5, origin: Origin { account: 1, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    // (The flip: the run took the pick and the mirror and made an ordinary row of the folder.)
    let mut flipped = base.clone();
    flipped.account_mut(1).unwrap().opened_public.clear();
    flipped.calendars.clear();
    flipped.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &flipped, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "the pick the server made ordinary does not come back");
    assert!(out.calendar(5).is_none(), "and neither does the mirror row");
    assert!(out.event(ev).is_none(), "its cached appointment goes with it");
    // (The plain close: no ordinary row stands, so the undo of the close itself restores both.)
    let mut closed = base.clone();
    closed.account_mut(1).unwrap().opened_public.clear();
    closed.calendars.clear();
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &closed, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"), "a pick the step itself closed stays restored");
    assert!(out.calendar(5).is_some(), "and its mirror with it");
}

/// Close first, sync second: the owner closed the pick while no ordinary row stood anywhere, and
/// a later Send/Receive made the folder an ordinary calendar. Undoing the Close itself must
/// bring the pick back — the ordinary row arrived after the Close and didn't retire the pick,
/// the Close did. Without the step's own mark an unrelated step's undo still honors the flip
/// (#1270 review, round 19).
#[test]
fn undoing_the_close_itself_restores_a_pick_though_an_ordinary_row_arrived_after_it() {
    use mailcraft_model::{AccountKind, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (`now`: the Close took pick and mirror, and the sync since made an ordinary row.)
    let mut now = base.clone();
    now.account_mut(1).unwrap().opened_public.clear();
    now.calendars.clear();
    now.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (The step being undone is the Close: its mark owns the question.)
    let touched = crate::undo::Touched::with_picks_closed(&[(1, "pf-x")]);
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &touched);
    assert!(out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"), "the undo of the Close brings the pick back");
    assert!(out.calendar(5).is_some(), "and the mirror the Close removed");
    // (An unrelated step against the same two mailboxes keeps honoring the sync's flip.)
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "without the step's mark the pick stays gone");
}

/// A table full to the cap, and a converted calendar wanting in: a row the sync removed since the
/// snapshot — one the step left alone and no other row shares a number with — gives up its place,
/// the same safe-slot rule the mirror insertion uses, and the pick stays retired either way
/// (#1270 review, round 19).
#[test]
fn a_full_table_lets_a_converted_calendar_take_a_place_the_sync_freed() {
    use mailcraft_model::{AccountKind, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mut now = base.clone();
    now.account_mut(1).unwrap().opened_public.clear();
    now.calendars.clear();
    now.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (A subscription came since the snapshot: the merge will count its place used, so the
    // converted calendar only fits when a removed row gives its own place up.)
    now.calendars.push(Calendar {
        id: 6_000,
        subscription: Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() }),
        ..Default::default()
    });
    let mut out = base.clone();
    while out.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + out.calendars.len() as u64;
        out.calendars.push(Calendar { id, ..Default::default() });
    }
    // (A row the sync removed since the snapshot — the step being undone never touched it.)
    out.calendars[7].origin = Origin { account: 1, id: "gone".into(), ..Default::default() };
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.calendars.iter().any(|c| c.id == 77), "the converted calendar takes the freed place");
    assert!(out.calendars.iter().all(|c| c.origin.id != "gone"), "and the removed row is gone");
    assert!(out.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "the pick stays retired");
}

/// The snapshot holds an ordinary row for the folder under an old number: an inventory had taken
/// that row and a later one remade the folder under a new number. The conversion reconciles by
/// server identity — the current row wins, the snapshot's appointments follow its number, and no
/// second ordinary row for the same account and server id stands (#1270 review, round 19).
#[test]
fn a_converted_calendar_replaces_the_old_row_for_the_same_server_id() {
    use mailcraft_model::{AccountKind, Event, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (The ordinary row the inventory remade: the snapshot still knows it under 88.)
    base.calendars.push(Calendar {
        id: 88,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let old_event = base.add_event(Event { calendar: 88, title: "Kept".into(), ..Default::default() }).expect("an appointment stands in the old row");
    let mut now = base.clone();
    now.account_mut(1).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 5 && c.id != 88);
    now.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    let ordinary: Vec<u64> = out
        .calendars
        .iter()
        .filter(|c| c.origin.account == 1 && c.origin.id == "pf-x" && c.group != mailcraft_model::PUBLIC_GROUP)
        .map(|c| c.id)
        .collect();
    assert_eq!(ordinary, vec![77], "one ordinary row for the server id, the current number");
    assert_eq!(out.event(old_event).map(|e| e.calendar), Some(77), "and the snapshot's appointment follows it");
}

/// A sync that turned a picked folder into an ordinary calendar made a calendar of its own, with
/// the appointments it downloaded: undoing an unrelated edit keeps that calendar and them, and the
/// closed pick stays closed (#1270 review).
#[test]
fn an_undo_keeps_the_ordinary_calendar_a_sync_made_of_a_picked_folder() {
    use mailcraft_model::{AccountKind, Event, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    base.add_event(Event { calendar: 5, origin: Origin { account: 1, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let mut flipped = base.clone();
    flipped.account_mut(1).unwrap().opened_public.clear();
    flipped.calendars.clear();
    flipped.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let downloaded = flipped
        .add_event(Event { calendar: 77, origin: Origin { account: 1, id: "ev-2".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let (back, _) = crate::undo::keep_in_step(base.clone(), &crate::undo::Touched::default(), &flipped, mailcraft_i18n::Lang::English);
    assert!(back.calendar(77).is_some(), "the ordinary calendar the sync made stays");
    assert!(back.event(downloaded).is_some(), "and the appointment it downloaded");
    assert!(back.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "the pick the server made ordinary stays closed");
    assert!(back.calendar(5).is_none(), "and its mirror is gone");
}

/// An ordinary calendar that already carried the folder's id beside the pick: an explicit Close of
/// the pick leaves it standing, and undoing the Close — the step that carries its pick — brings
/// the pick and its mirror back; that calendar is no conversion the sync made. A pick the step
/// never closed went the very same way without it: the sync retired it beside the standing row,
/// and undoing an unrelated step must not raise that pick over the server's word (#1270 review).
#[test]
fn undoing_a_close_restores_a_pick_whose_id_an_ordinary_calendar_shares() {
    use mailcraft_model::{AccountKind, Mailbox};
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    base.calendars.push(Calendar {
        id: 6,
        name: "Mine".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mut closed = base.clone();
    closed.account_mut(1).unwrap().opened_public.clear();
    closed.calendars.retain(|c| c.id != 5);
    // (The step being undone was the Close itself.)
    let closed_by_step = crate::undo::Touched::with_picks_closed(&[(1, "pf-x")]);
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &closed, &closed_by_step);
    assert!(out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"), "the closed pick comes back");
    assert!(out.calendar(5).is_some(), "with its mirror");
    assert!(out.calendar(6).is_some(), "and the ordinary calendar stands");
    // (The same mailbox pair under an unrelated step: the pick vanished outside it, the sync
    // retired it beside the standing row — the next run asked for the folder as an ordinary
    // calendar and got its way — and the undo leaves it retired.)
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &closed, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "a pick the sync retired stays retired: {out:?}");
    assert!(out.calendar(5).is_none(), "and its mirror stays gone");
    assert!(out.calendar(6).is_some(), "while the ordinary calendar stands");
}

/// A list that calls a picked folder an ordinary calendar retires the pick even when the ordinary
/// row it finds needs no update. The retired pick is a change of its own: a direct caller of the
/// list — outside the directory wrapper, which records a revision apart — must see it move the
/// revision, or the selection change never reaches the mailbox file (#1270 review).
#[test]
fn a_pick_the_calendar_list_retires_moves_the_revision() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    // (The state a read leaves behind, made directly: the ordinary row the folder now stands
    // for and the account's main calendar, each matching the list below line for line — so
    // only the retired pick can move the revision.)
    let own = s.mailbox.alloc_id();
    let main = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id: own,
        name: "Team / Holidays".into(),
        rights: mailcraft_model::Rights::default(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: main,
        name: "Calendar".into(),
        rights: mailcraft_model::Rights::default(),
        origin: Origin { account, id: String::new(), ..Default::default() },
        ..Default::default()
    });
    let stood = s.rev();
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-holidays".into(), name: "Team / Holidays".into(), ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        s.mailbox.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-holidays"),
        "the list that calls the folder ordinary retires the pick: {answer}"
    );
    assert_ne!(s.rev(), stood, "the retired pick moves the revision though no row needed an update: {answer}");
    assert!(s.mailbox.calendar(own).is_some(), "and the ordinary row stands untouched");
}

/// Repair can leave a picked mirror and an ordinary row under one server identity. When the list
/// then calls that id an ordinary calendar, the mirror goes and the descriptor belongs to the
/// ordinary row that survives it: starting from nothing would make a second row for a calendar
/// the mailbox already holds, and the complete-list sweep would keep both (#1270 review).
#[test]
fn an_ordinary_descriptor_reuses_the_row_that_survived_its_mirror() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    // (The mirror first, as repair can leave it, and the ordinary row beside it.)
    s.mailbox.calendars.push(Calendar {
        id: 41,
        name: "Team / Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 42,
        name: "Team / Holidays".into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let answer = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar { id: "pf-holidays".into(), name: "Team / Holidays".into(), ..Default::default() },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    let rows: Vec<&Calendar> = s.mailbox.calendars.iter().filter(|c| c.origin.id == "pf-holidays").collect();
    assert_eq!(rows.len(), 1, "the ordinary row the mirror left behind stands alone: {answer}");
    assert_eq!(rows[0].id, 42, "the very row that survived the mirror");
    assert_ne!(rows[0].group, mailcraft_model::PUBLIC_GROUP, "no public row stands under the id the list calls ordinary");
    assert!(s.mailbox.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-holidays"), "the pick went with its mirror");
}

/// The trim that makes room evicts a public mirror — and the deletions that were only the
/// mirror's go with it, as a direct close drops them: kept, they would ride the next upload under
/// a number-sharer's editable rights once the read-only row that held them back is gone. A
/// deletion of another calendar stays (#1270 review).
#[test]
fn the_trim_drops_the_deletions_the_evicted_mirror_owned() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    then.calendars.push(Calendar {
        id: 5_010,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    then.calendars.push(Calendar { id: 4_000, origin: Origin { account, id: "own-other".into(), ..Default::default() }, ..Default::default() });
    // (A deletion of an appointment the server already lost, saved under the mirror's number —
    // and one of another calendar's, unrelated to the mirror.)
    then.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Delete,
        event: 890,
        remote: "srv-890".into(),
        base: Some(Box::new(Event {
            id: 890,
            calendar: 5_010,
            origin: Origin { account, id: "ev-890".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    then.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Delete,
        event: 891,
        remote: "srv-891".into(),
        base: Some(Box::new(Event {
            id: 891,
            calendar: 4_000,
            origin: Origin { account, id: "ev-891".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, origin: Origin { account, id: format!("fill-{id}"), ..Default::default() }, ..Default::default() });
    }
    // (Now: the sync took one calendar away — but the step being undone is the one that took it,
    // so it isn't a spare — and a subscription took a place, overfilling the merged table.)
    let mut now = then.clone();
    now.calendars.retain(|c| c.origin.id != "own-other");
    now.calendars.push(Calendar {
        id: 6_000,
        subscription: Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() }),
        ..Default::default()
    });
    assert!(now.calendars.len() <= crate::cmd::remote::MAX_CALENDARS, "the live table fits");
    let touched = crate::undo::Touched::with_calendars(&[(account, "own-other")]);
    let (back, _) = crate::undo::keep_in_step(then, &touched, &now, mailcraft_i18n::Lang::English);
    assert!(back.calendars.iter().all(|c| c.id != 5_010), "the mirror gave up its place to the subscription");
    assert!(back.event_changes.iter().all(|c| c.event != 890), "the deletion only the mirror owned went with it: {:?}", back.event_changes);
    assert!(back.event_changes.iter().any(|c| c.event == 891), "and the other calendar's deletion stays queued");
}

/// The same through the shared-number trim: repair left another account's ordinary row under the
/// mirror's number, only the mirror's row gives up its place — and the mirror's deletion goes with
/// it, while a deletion the surviving sharer could own stays (#1270 review).
#[test]
fn the_shared_trim_drops_the_deletion_the_evicted_mirror_owned() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    let other = s
        .run(
            "account.add",
            &json!({"email": "bob@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let mut then = s.mailbox.clone();
    // (The mirror and Bob's own row under one number, as repair can leave them.)
    then.calendars.push(Calendar {
        id: 5_010,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    then.calendars.push(Calendar {
        id: 5_010,
        name: "Bob's".into(),
        origin: Origin { account: other, id: "bob-own".into(), ..Default::default() },
        ..Default::default()
    });
    then.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Delete,
        event: 890,
        remote: "srv-890".into(),
        base: Some(Box::new(Event {
            id: 890,
            calendar: 5_010,
            origin: Origin { account, id: "ev-890".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    then.event_changes.push(EventChange {
        account: other,
        kind: EventChangeKind::Delete,
        event: 891,
        remote: "srv-891".into(),
        base: Some(Box::new(Event {
            id: 891,
            calendar: 5_010,
            origin: Origin { account: other, id: "ev-891".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    // (A deletion queued under this account whose base record is told to be Bob's: the evicted
    // mirror never owned it, so the trim must leave it to its own account.)
    then.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Delete,
        event: 892,
        remote: "srv-892".into(),
        base: Some(Box::new(Event {
            id: 892,
            calendar: 5_010,
            origin: Origin { account: other, id: "ev-892".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, origin: Origin { account, id: format!("fill-{id}"), ..Default::default() }, ..Default::default() });
    }
    // (One filler the step itself took away, so the trim must not take it for a spare.)
    let held = then.calendars.iter().rev().find(|c| c.origin.id.starts_with("fill-")).map(|c| (c.id, c.origin.id.clone())).unwrap();
    let mut now = then.clone();
    now.calendars.retain(|c| c.id != held.0);
    now.calendars.push(Calendar {
        id: 6_000,
        subscription: Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() }),
        ..Default::default()
    });
    assert!(now.calendars.len() <= crate::cmd::remote::MAX_CALENDARS, "the live table fits");
    let touched = crate::undo::Touched::with_calendars(&[(account, held.1.as_str())]);
    let (back, _) = crate::undo::keep_in_step(then, &touched, &now, mailcraft_i18n::Lang::English);
    assert!(back.calendars.iter().any(|c| c.id == 5_010 && c.origin.account == other), "Bob's row under the shared number stands");
    assert!(back.calendars.iter().all(|c| !(c.id == 5_010 && c.origin.account == account)), "the mirror's row gave up its place");
    assert!(back.event_changes.iter().all(|c| c.event != 890), "the deletion only the mirror owned went with it: {:?}", back.event_changes);
    assert!(back.event_changes.iter().any(|c| c.event == 891), "and the deletion Bob's own row could own stays");
    assert!(
        back.event_changes.iter().any(|c| c.event == 892),
        "and so does the one queued here whose base is Bob's record: {:?}",
        back.event_changes
    );
}

/// A browse result that arrives where no browse was asked for — after another mailbox was opened
/// under the same account number, address and server — makes no listing there; a result that
/// settles the browse the session is waiting on still does (#1270 review).
#[test]
fn a_browse_result_nobody_asked_for_makes_no_listing() {
    let (mut s, account) = session();
    // (Nothing asked in this mailbox: the result belongs to an earlier opening.)
    apply_browse(&mut s, result(account, Some(listing()), false));
    assert!(s.public_folders.get(&account).is_none_or(|l| l.folders.is_none()), "no listing from a browse nobody asked for");
    // (The browse this opening asked for settles as ever.)
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    assert_eq!(s.public_folders.get(&account).and_then(|l| l.folders.as_ref()).map(Vec::len), Some(2), "the pending browse settles");
    assert!(!s.public_folders[&account].asked, "and is no longer pending");
}

/// An ordinary calendar that happens to carry a shown folder's id is no proof that a sync closed
/// the pick: a pick still shown in the mailbox the undo runs from, or one the undo restores
/// against another server's settings, stays (#1270 review).
#[test]
fn an_ordinary_calendar_with_the_folders_id_is_no_proof_the_pick_was_closed() {
    use mailcraft_model::{AccountKind, Mailbox};
    let make = || {
        let mut base = Mailbox::default();
        let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
        base.accounts.push(a);
        base.calendars.push(Calendar {
            id: 5,
            name: "Team".into(),
            group: "Public Folders".into(),
            rights: Rights::Read,
            origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
        base
    };
    let ordinary =
        Calendar { id: 77, name: "Team".into(), origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() }, ..Default::default() };
    // (The pick was saved beside an ordinary calendar of that id: it is still shown there.)
    let mut now = make();
    now.calendars.clear();
    now.calendars.push(ordinary.clone());
    let mut out = make();
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"), "a pick still shown stays");
    // (The undo restores settings of another server: a calendar of that id there is no flip.)
    let mut now = make();
    now.account_mut(1).unwrap().opened_public.clear();
    now.account_mut(1).unwrap().ews =
        Some(mailcraft_model::EwsServer { url: "https://new.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    now.calendars.clear();
    now.calendars.push(ordinary);
    let mut out = make();
    out.account_mut(1).unwrap().ews =
        Some(mailcraft_model::EwsServer { url: "https://old.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(
        out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"),
        "the old server's pick stays: {:?}",
        out.account(1).unwrap().opened_public
    );
}

/// The undo's final trim takes the public mirror's row and nothing else when an ordinary calendar
/// shares its local number — the sharer stands with its appointment (#1270, #1365 reviews).
#[test]
fn the_undo_trim_spares_an_ordinary_calendar_sharing_the_mirrors_number() {
    use mailcraft_model::{Event, Mailbox};
    let mut out = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: mailcraft_model::AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-q".into(), name: "Q".into(), kind: PublicFolderKind::Calendar });
    out.accounts.push(a);
    for id in 1..=199u64 {
        out.calendars.push(Calendar {
            id,
            name: format!("Own {id}"),
            origin: Origin { account: 1, id: format!("own-{id}"), ..Default::default() },
            ..Default::default()
        });
    }
    out.calendars.push(Calendar {
        id: 500,
        name: "Mirror".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-q".into(), ..Default::default() },
        ..Default::default()
    });
    out.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        origin: Origin { account: 1, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let kept =
        out.add_event(Event { calendar: 500, origin: Origin { account: 1, id: "ev-w".into(), ..Default::default() }, ..Default::default() }).unwrap();
    assert!(
        out.calendars.len() > crate::cmd::remote::MAX_CALENDARS,
        "the table is overfull: {}/{}",
        out.calendars.len(),
        crate::cmd::remote::MAX_CALENDARS
    );
    let now = out.clone();
    let (merged, _said) = crate::undo::keep_in_step(out, &crate::undo::Touched::default(), &now, mailcraft_i18n::Lang::English);
    assert_eq!(merged.calendars.len(), crate::cmd::remote::MAX_CALENDARS, "the trim made room");
    assert!(merged.calendars.iter().any(|c| c.origin.id == "own-work"), "Work stands");
    assert!(merged.event(kept).is_some(), "and its appointment");
    assert!(merged.calendars.iter().all(|c| c.origin.id != "pf-q" || c.group != "Public Folders"), "the mirror gave up the place");
}

/// The trim tells the mirror's row by its group even when a saved file holds the mirror and an
/// ordinary calendar under one number, one account and one remote id: only the mirror's row gives
/// up the place, the ordinary row stands (#1270, #1365 reviews).
#[test]
fn the_undo_trim_spares_an_ordinary_calendar_sharing_the_mirror_s_every_id() {
    use mailcraft_model::Mailbox;
    let mut out = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: mailcraft_model::AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-q".into(), name: "Q".into(), kind: PublicFolderKind::Calendar });
    out.accounts.push(a);
    for id in 1..=199u64 {
        out.calendars.push(Calendar {
            id,
            name: format!("Own {id}"),
            origin: Origin { account: 1, id: format!("own-{id}"), ..Default::default() },
            ..Default::default()
        });
    }
    out.calendars.push(Calendar {
        id: 500,
        name: "Mirror".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-q".into(), ..Default::default() },
        ..Default::default()
    });
    // (`now` holds the mirror but no ordinary row of the folder — so no sync flip is claimed and
    // the trim below really runs.)
    let now = out.clone();
    // (The twin of the test above: the step being restored brings an ordinary row carrying the
    // mirror's remote id as well, as a file the repair never split can hold both under one
    // identity.)
    out.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        origin: Origin { account: 1, id: "pf-q".into(), ..Default::default() },
        ..Default::default()
    });
    assert!(
        out.calendars.len() > crate::cmd::remote::MAX_CALENDARS,
        "the table is overfull: {}/{}",
        out.calendars.len(),
        crate::cmd::remote::MAX_CALENDARS
    );
    let (merged, _said) = crate::undo::keep_in_step(out, &crate::undo::Touched::default(), &now, mailcraft_i18n::Lang::English);
    assert_eq!(merged.calendars.len(), crate::cmd::remote::MAX_CALENDARS, "the trim made room");
    assert!(merged.calendars.iter().any(|c| c.origin.id == "pf-q" && c.group != "Public Folders"), "the ordinary row sharing every id stands");
    assert!(merged.calendars.iter().all(|c| c.origin.id != "pf-q" || c.group != "Public Folders"), "only the mirror gave up the place");
}

/// A complete list of the account's own calendars takes the gone row by its identity: a public
/// mirror the repair left on the same number stands, and events naming the shared number stay
/// while it claims it (#1270 review).
#[test]
fn a_gone_from_the_list_spares_the_mirror_sharing_its_number() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Gone".into(),
        origin: Origin { account, id: "own-gone".into(), ..Default::default() },
        ..Default::default()
    });
    let mirror_ev = s
        .mailbox
        .add_event(Event { calendar: 40, origin: Origin { account, id: "ev-pf".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let own_ev = s
        .mailbox
        .add_event(Event { calendar: 40, origin: Origin { account, id: "ev-own".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "own-gone"), "the calendar the list doesn't carry goes");
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-h" && c.group == "Public Folders"), "the mirror the list says nothing of stands");
    assert!(s.mailbox.event(mirror_ev).is_some(), "the mirror's cached appointment stands");
    assert!(s.mailbox.event(own_ev).is_some(), "and the one that may belong to either while the number is shared");
}

/// The gone sweep gives up waiting edits before its survivor check looks at the rows still
/// standing: an edit of an event on the gone calendar's number is kept — event and queued change
/// alike — while another row, here the public mirror, still claims that number (#1270 review).
#[test]
fn a_queued_edit_on_a_shared_number_survives_the_gone_sweep() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 40,
        name: "Gone".into(),
        origin: Origin { account, id: "own-gone".into(), ..Default::default() },
        ..Default::default()
    });
    let own = s
        .mailbox
        .add_event(Event {
            calendar: 40,
            title: "Changed here".into(),
            origin: Origin { account, id: "ev-own".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    // (The server's copy, before the edit here — the change has something left to tell.)
    let base = Event {
        calendar: 40,
        title: "As the server has it".into(),
        origin: Origin { account, id: "ev-own".into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Update,
        event: own,
        remote: "ev-own".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "own-gone"), "the calendar the list doesn't carry goes");
    assert!(s.mailbox.event(own).is_some(), "the event on the shared number stands");
    assert_eq!(s.mailbox.event(own).unwrap().calendar, 40, "and stays where it was, not rehomed");
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.event == own && c.kind == EventChangeKind::Update),
        "the waiting edit stands while the mirror still claims the number"
    );
    // Closing the folder takes the mirror: the edit couldn't go up from it, and the appointment
    // stays on this computer (#3184 review).
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-h"})).unwrap();
    let kept = s.mailbox.event(own).expect("the appointment with the unsent edit stays");
    assert!(kept.calendar != 40 && kept.origin.is_local(), "{} {:?}", kept.calendar, kept.origin);
    assert_eq!(kept.title, "Changed here");
    assert!(s.mailbox.event_changes.iter().all(|c| c.event != own));
}

/// An appointment not sent yet, on an ordinary calendar that goes from the server while this
/// account's public mirror stays under its number: it is kept on this computer, as the mirror
/// takes nothing (#3184 review).
#[test]
fn an_unsent_appointment_leaves_a_number_only_a_mirror_keeps() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    for (name, group, rights, remote) in [("Team", "Public Folders", Rights::Read, "pf-h"), ("Gone", "", Rights::Edit, "own-gone")] {
        s.mailbox.calendars.push(Calendar {
            id: 40,
            name: name.into(),
            group: group.into(),
            rights,
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let origin = Origin { account, ..Default::default() };
    let new = s.mailbox.add_event(Event { calendar: 40, title: "Not sent".into(), origin, ..Default::default() }).unwrap();
    s.mailbox.event_changes.push(EventChange { account, kind: EventChangeKind::Create, event: new, token: "t".into(), ..Default::default() });
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    let kept = s.mailbox.event(new).expect("the appointment stays");
    assert!(kept.calendar != 40 && kept.origin.is_local(), "{} {:?}", kept.calendar, kept.origin);
    assert!(s.mailbox.event_changes.iter().all(|c| c.event != new));
}

/// The undo trim and the eviction that makes room for a returning public calendar both stop at a
/// number another row shares: here the public calendar is the one that waits — the sync-removed
/// row shares its number with a staying row, and sweeping by the number alone would take the
/// sharer's row and its cached appointment with it (#1270, #1365 reviews).
#[test]
fn a_returning_public_calendar_waits_rather_than_take_a_number_sharer() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let row = |id: u64, remote: &str| Calendar {
        id,
        name: format!("cal {remote}"),
        group: "My Calendars".into(),
        origin: Origin { account, id: remote.into(), ..Default::default() },
        ..Default::default()
    };
    let mut now = s.mailbox.clone();
    now.calendars.push(row(777, "y-777"));
    let mut n: u64 = 1000;
    while now.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
        n = n.saturating_add(1);
        now.calendars.push(row(n, &format!("fill-{n}")));
    }
    // (An appointment on the shared number: its owner can't be told while two rows claim it.)
    let shared_ev = *now.events.keys().next().unwrap();
    now.event_mut(shared_ev).unwrap().calendar = 777;
    // (The mailbox the undo goes back to: the mirror and one 777 row are what a sync removed
    // since the snapshot; the other 777 row stands in both.)
    let mut out = now.clone();
    out.calendars.retain(|c| c.group != mailcraft_model::PUBLIC_GROUP);
    out.calendars.push(row(777, "x-777"));
    let waiting = crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(
        out.calendars.iter().any(|c| c.origin.id == "y-777"),
        "the sharer's row stands: {:?}",
        out.calendars.iter().map(|c| (c.id, &c.origin.id)).collect::<Vec<_>>()
    );
    assert!(out.event(shared_ev).is_some(), "and the appointment on the shared number");
    assert!(!out.calendars.iter().any(|c| c.group == mailcraft_model::PUBLIC_GROUP), "the returning public calendar waits");
    assert!(!waiting.is_empty(), "and the owner hears it waits");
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
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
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

/// A list that claims an unshown public folder is the main calendar before its real main
/// descriptor: `tidy` lets the first claim settle which calendar the list calls main, and the
/// refusal would then face a list whose main flag was already eaten — the no-main branch, the
/// account's own calendar left untouched. The bogus descriptor is refused before `tidy`, so the
/// real main stands and is updated as the list says (#1270 review).
#[test]
fn a_bogus_public_main_claim_does_not_eat_the_real_main_calendar() {
    let (mut s, account) = session();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    let applied = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar {
                    id: "pf-not-shown".into(),
                    name: "Claimed".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    main: true,
                    ..Default::default()
                },
                RemoteCalendar {
                    id: "own-main".into(),
                    name: String::new(),
                    main: true,
                    color: Some(mailcraft_model::Rgb(1, 2, 3)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(applied["complete"], json!(false), "a refused claim leaves the list saying nothing of a sweep: {applied}");
    let main = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id.is_empty()).expect("the main calendar stands");
    assert_eq!(main.color, mailcraft_model::Rgb(1, 2, 3), "the list's word about the main calendar is kept");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-not-shown"), "the refused descriptor made no mirror");
    assert!(s.mailbox.calendars.iter().all(|c| c.group != mailcraft_model::PUBLIC_GROUP), "and no public row stands");
}

/// The same bogus descriptor without the main claim, standing in front of the ordinary
/// descriptor of its own id: `tidy` deduplicates by id and would keep the public one — which
/// the refusal then removes — and drop the ordinary descriptor beside it. Refused before
/// `tidy`, the ordinary descriptor stands in its own deduplication slot (#1270 review).
#[test]
fn a_bogus_public_descriptor_does_not_take_the_deduplication_slot() {
    let (mut s, account) = session();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    let applied = crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: "Bogus".into(), group: mailcraft_model::PUBLIC_GROUP.into(), ..Default::default() },
                RemoteCalendar {
                    id: "own-main".into(),
                    name: String::new(),
                    main: true,
                    color: Some(mailcraft_model::Rgb(1, 2, 3)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(applied["complete"], json!(false), "a refused descriptor leaves the list saying nothing of a sweep: {applied}");
    let main = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id.is_empty()).expect("the main calendar stands");
    assert_eq!(main.color, mailcraft_model::Rgb(1, 2, 3), "the ordinary descriptor of its id was the one kept");
    assert!(s.mailbox.calendars.iter().all(|c| c.group != mailcraft_model::PUBLIC_GROUP), "no public row of it stands");
}

/// Closing a book that holds a contact of another account that can't have a main contacts folder
/// (at the folder limit, none yet) is refused before the pick, the book or the contact change:
/// the contact would otherwise name a folder number that is gone, and the next load would cut it
/// loose from its server (#1270 review).
#[test]
fn closing_a_book_with_a_contact_that_has_nowhere_to_go_is_refused() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner, MAX_CONTACT_FOLDERS};
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-book".into(),
        name: "Phones".into(),
        kind: PublicFolderKind::Contacts,
    });
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    for n in 0..MAX_CONTACT_FOLDERS {
        s.mailbox.contact_folders.push(ContactFolder { id: 100 + n as u64, account: other, remote: format!("books/{n}"), ..Default::default() });
    }
    assert!(s.mailbox.main_contact_folder(other).is_none(), "Bob has no main folder and no room for one");
    let foreign = s.mailbox.add_contact(Contact {
        folder: 60,
        origin: Origin { account: other, id: "c-b".into(), ..Default::default() },
        ..Default::default()
    });
    assert!(crate::cmd::public_folders::forget(&mut s.mailbox, account, "pf-book").is_err(), "the close is refused");
    assert!(s.mailbox.account(account).unwrap().opened_public.iter().any(|o| o.id == "pf-book"), "the pick stands");
    assert!(s.mailbox.contact_folders.iter().any(|f| f.id == 60), "and the book's row");
    assert_eq!(s.mailbox.contact(foreign).unwrap().folder, 60, "and the contact stays where it was");
}

/// A folder that is shown already, or one over the account's limit, is refused before the owner is
/// asked: the target the question is held to is none, as the command would refuse it too (#1270
/// review).
#[test]
fn an_open_or_over_the_limit_folder_reaches_no_approval() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    let another = PublicFolder { id: "pf-rooms".into(), name: "Rooms".into(), kind: PublicFolderKind::Calendar };
    apply_browse(&mut s, result(account, Some([listing(), vec![another]].concat()), false));
    let ask = json!({"account": account, "id": "pf-holidays"});
    assert!(crate::cmd::public_folders::target(&s, "publicFolders.open", &ask).is_some(), "a listed, unshown folder is asked about");
    let others = ["pf-rooms", "pf-phones"].map(|id| json!({"account": account, "id": id}));
    let asked = |s: &Session| others.clone().map(|other| crate::cmd::public_folders::target(s, "publicFolders.open", &other).is_some());
    s.run("publicFolders.open", &ask).unwrap();
    assert!(crate::cmd::public_folders::target(&s, "publicFolders.open", &ask).is_none(), "a folder already shown isn't");
    assert_eq!(asked(&s), [true, true], "another calendar and an address book are, below the limit");
    // (An account at its limit: every further folder would be turned down.)
    let owner = s.mailbox.account_mut(account).unwrap();
    while owner.opened_public.len() < mailcraft_model::MAX_PUBLIC_FOLDERS {
        let n = owner.opened_public.len();
        owner.opened_public.push(PublicFolder { id: format!("pf-fill-{n}"), name: format!("Fill {n}"), kind: PublicFolderKind::Calendar });
    }
    assert_eq!(asked(&s), [false, false], "nor is either over the limit");
}

#[test]
fn agent_questions_keep_public_folder_refusals() {
    let empty = Session::empty();
    let verdict = crate::agent::check(&empty, "publicFolders.open", &json!({"id": "pf-holidays"}), &[]);
    assert!(
        matches!(&verdict, crate::agent::Verdict::Refuse(why) if why == "not available: public folders open under an Exchange server account"),
        "{verdict:?}"
    );

    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    let check = |id: &str| crate::agent::check(&s, "publicFolders.open", &json!({"account": account, "id": id}), &[]);
    let verdict = check("pf-elsewhere");
    assert!(matches!(&verdict, crate::agent::Verdict::Refuse(why) if why.contains("last listing")), "{verdict:?}");
    let verdict = check("pf-phones");
    assert!(
        matches!(&verdict, crate::agent::Verdict::Ask(crate::agent::Class::Accounts, what) if what.contains("address book")),
        "an address book is a valid target for the owner's question: {verdict:?}"
    );
    let close = json!({"account": account, "id": "pf-elsewhere"});
    let verdict = crate::agent::check(&s, "publicFolders.close", &close, &[]);
    assert!(matches!(&verdict, crate::agent::Verdict::Refuse(why) if why == "not available: no public folder is shown"), "{verdict:?}");
    assert_eq!(s.run("publicFolders.close", &close).unwrap_err(), crate::CmdError::Disabled("no public folder is shown".into()));

    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    let verdict = crate::agent::check(&s, "publicFolders.open", &json!({"account": account, "id": "pf-holidays"}), &[]);
    assert!(matches!(&verdict, crate::agent::Verdict::Refuse(why) if why.contains("That public folder is shown already.")), "{verdict:?}");
    let verdict = crate::agent::check(&s, "publicFolders.close", &close, &[]);
    assert!(matches!(&verdict, crate::agent::Verdict::Refuse(why) if why.contains("That public folder isn't shown.")), "{verdict:?}");
}

#[test]
fn agent_questions_keep_public_folder_forget_refusal() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-x".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.clear();
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    while s.mailbox.calendars.len() <= crate::cmd::remote::MAX_CALENDARS {
        let id = 1_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, subscription: Some(Default::default()), ..Default::default() });
    }
    let made = s.mailbox.add_event(mailcraft_model::Event { calendar: 500, title: "Mine".into(), ..Default::default() }).unwrap();
    let params = json!({"account": account, "id": "pf-x"});
    let verdict = crate::agent::check(&s, "publicFolders.close", &params, &[]);
    let command = s.run("publicFolders.close", &params).unwrap_err().to_string();
    assert!(command.contains("no room for a calendar"), "{command}");
    assert!(matches!(&verdict, crate::agent::Verdict::Refuse(why) if why == &command), "{verdict:?}; command: {command}");
    assert!(s.mailbox.account(account).unwrap().opened_public.iter().any(|folder| folder.id == "pf-x"));
    assert!(s.mailbox.event(made).is_some());
}

/// A session whose account has the public folder `pf-h` picked, its mirror and an editable
/// `Work` calendar of the account sharing the local number 500, and `Work`'s appointment on it.
fn shared_number_session() -> (Session, u64, u64) {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let start = 1_791_795_600;
    let work = s
        .mailbox
        .add_event(Event {
            calendar: 500,
            title: "Planning".into(),
            start: mailcraft_time::DateTime::from_timestamp(start, 0),
            end: mailcraft_time::DateTime::from_timestamp(start + 3_600, 0),
            origin: Origin { account, id: "ev-w".into(), change_key: "k1".into(), ..Default::default() },
            categories: vec!["Blue".into()],
            ..Default::default()
        })
        .unwrap();
    (s, account, work)
}

/// A public folder whose row shares its local number with another calendar takes no appointments
/// from a read: the rights check and the edits find the first row of that number, and an
/// editable `Work` would hand its rights to them. Nothing is merged or removed; closing the
/// folder and opening it again gives it a number of its own (#1270 review).
#[test]
fn a_public_download_is_refused_while_the_folder_shares_its_number() {
    let (mut s, account, work) = shared_number_session();
    let start = 1_791_795_600;
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-h".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: start - 86_400,
        to: start + 86_400,
        complete: true,
        events: Vec::new(),
        ..Default::default()
    };
    let before = s.mailbox.events.len();
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).is_err(), "the merge is refused");
    assert_eq!(s.mailbox.events.len(), before, "nothing was added or removed");
    assert!(s.mailbox.event(work).is_some(), "least of all Work's appointment, which an empty complete public read would have taken");
}

/// An ordinary download of `Work`, whose number a mirror shares, waits: an appointment under
/// one number tells nobody which row it belongs to, so no merge may answer for it — neither a
/// deletion inferred from absence nor anything else. The round-25 merge that promised to sweep
/// nothing was one step short: the read defers until closing and reopening the folder gives the
/// calendars numbers of their own (#1270 review round 32).
#[test]
fn an_ordinary_download_is_refused_while_a_mirror_shares_its_number() {
    let (mut s, account, work) = shared_number_session();
    let start = 1_791_795_600;
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "own-work".into(),
        from: start - 86_400,
        to: start + 86_400,
        complete: true,
        has_categories: true,
        events: Vec::new(),
        ..Default::default()
    };
    let before = s.mailbox.events.len();
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).is_err(), "the read waits while a mirror shares the number");
    assert_eq!(s.mailbox.events.len(), before, "nothing was added or removed");
    assert!(s.mailbox.event(work).is_some(), "least of all Work's appointment, which the empty complete read would have answered for");
}

/// The shared-number deferral reaches only rows whose number a mirror shares: an ordinary row
/// with a number of its own beside the mirror still reconciles categories the server doesn't
/// have (the change that sends them is queued), as ever (#1270 review round 32).
#[test]
fn an_ordinary_download_of_an_exclusive_number_still_queues_its_category_update() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 501,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let start = 1_791_795_600;
    let work = s
        .mailbox
        .add_event(Event {
            calendar: 501,
            title: "Planning".into(),
            start: mailcraft_time::DateTime::from_timestamp(start, 0),
            end: mailcraft_time::DateTime::from_timestamp(start + 3_600, 0),
            origin: Origin { account, id: "ev-w".into(), change_key: "k1".into(), ..Default::default() },
            categories: vec!["Blue".into()],
            ..Default::default()
        })
        .unwrap();
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "own-work".into(),
        from: start - 86_400,
        to: start + 86_400,
        complete: false,
        has_categories: true,
        events: vec![RemoteEvent {
            id: "ev-w".into(),
            change_key: "k1".into(),
            title: "Planning".into(),
            start,
            end: start + 3_600,
            categories: Vec::new(),
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.event == work && c.remote == "ev-w"),
        "the categories the server lacks wait to be sent: {:?}",
        s.mailbox.event_changes.len()
    );
}

/// One server id answers as a mirror stored before an ordinary row. With numbers apart, the
/// group-less download joins the ordinary row, as `calendar_for` prefers, and the merge
/// classifies it by that row rather than by the mirror the table order shows first — the
/// appointment's categories the server lacks still queue the update that sends them, and the
/// read-only promise stays on the mirror's row. With one shared number the same read defers:
/// an appointment under that number could belong to either row, and the merge could answer for
/// the mirror's day (#1270 review rounds 30 and 32).
#[test]
fn a_group_less_download_prefers_the_ordinary_row_and_defers_over_a_shared_number() {
    let start = 1_791_795_600;
    let download = |account: mailcraft_model::Id, calendar: &str| EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: calendar.into(),
        from: start - 86_400,
        to: start + 86_400,
        complete: false,
        has_categories: true,
        events: vec![RemoteEvent {
            id: "ev-x".into(),
            change_key: "k1".into(),
            title: "Planning".into(),
            start,
            end: start + 3_600,
            categories: Vec::new(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let session_with = |ordinary: mailcraft_model::Id| {
        let (mut s, account) = session();
        s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
            id: "pf-x".into(),
            name: "Shared Number".into(),
            kind: PublicFolderKind::Calendar,
        });
        // (The mirror stands first: the table order must not say what the download answered for.)
        s.mailbox.calendars.push(Calendar {
            id: 470,
            name: "Shared Number".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox.calendars.push(Calendar {
            id: ordinary,
            name: "Shared Number".into(),
            origin: Origin { account, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
        let work = s
            .mailbox
            .add_event(mailcraft_model::Event {
                calendar: ordinary,
                title: "Planning".into(),
                start: mailcraft_time::DateTime::from_timestamp(start, 0),
                end: mailcraft_time::DateTime::from_timestamp(start + 3_600, 0),
                origin: Origin { account, id: "ev-x".into(), change_key: "k1".into(), ..Default::default() },
                categories: vec!["Blue".into()],
                ..Default::default()
            })
            .unwrap();
        (s, account, work)
    };
    // (The ordinary row with a number of its own: it answers, and its categories queue.)
    let (mut s, account, work) = session_with(471);
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download(account, "pf-x"), &|_| 0).unwrap();
    assert_eq!(merged.calendar, 471, "the ordinary row answers, mirror order notwithstanding");
    assert!(
        s.mailbox.calendars.iter().any(|c| c.id == 470 && c.group == mailcraft_model::PUBLIC_GROUP && c.rights == Rights::Read),
        "the read-only promise stays the mirror's own"
    );
    assert!(
        s.mailbox.calendars.iter().any(|c| c.id == 471 && c.rights == Rights::default()),
        "the ordinary row keeps its editable rights: the number alone classifies nothing"
    );
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.event == work && c.remote == "ev-x"),
        "the ordinary row's categories still queue their update: {:?}",
        s.mailbox.event_changes.len()
    );
    // (The same rows on one shared number: ownership is ambiguous and the read waits.)
    let (mut s, account, work) = session_with(470);
    let before = s.mailbox.events.len();
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download(account, "pf-x"), &|_| 0).is_err(), "one number, two rows: the merge defers");
    assert_eq!(s.mailbox.events.len(), before, "and nothing was merged while it waited");
    assert!(s.mailbox.event(work).is_some(), "the appointment under the shared number stands untouched");
}

/// A group that holds nothing but white space names no group, exactly as the empty one does:
/// the read resolves like a group-less download — onto the read-only mirror standing under the
/// server id — instead of treating the white space as an ordinary group name and building a
/// fresh editable row beside the mirror, where the appointments would sit writable and outside
/// the mirror's sweep (#1270 review round 32).
#[test]
fn a_white_space_only_group_resolves_like_no_group_at_all() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-w".into(),
        name: "Team / Wide".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 480,
        name: "Team / Wide".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-w".into(), ..Default::default() },
        ..Default::default()
    });
    let start = 1_791_795_600;
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-w".into(),
        group: " ".into(),
        from: start - 86_400,
        to: start + 86_400,
        complete: false,
        events: vec![RemoteEvent {
            id: "ev-w".into(),
            change_key: "k1".into(),
            title: "Wide day".into(),
            start,
            end: start + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    let before = s.mailbox.calendars.len();
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.calendar, 480, "the white space is no group name: the mirror answers, as for the empty one");
    assert_eq!(s.mailbox.calendars.len(), before, "no ordinary row was built beside the mirror");
    assert!(s.mailbox.events.values().any(|e| e.calendar == 480 && e.title == "Wide day"), "the day joined the mirror");
}

/// A picked folder that has no cached row yet and is listed twice — as an ordinary calendar and
/// as a public one — is the ordinary calendar whichever descriptor comes first, and the list says
/// it isn't whole (#1270 review).
#[test]
fn a_folder_listed_both_ways_is_the_ordinary_calendar_in_either_order() {
    for ordinary_first in [true, false] {
        let (mut s, account) = session();
        s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
            id: "pf-new".into(),
            name: "Team".into(),
            kind: PublicFolderKind::Calendar,
        });
        let main = RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() };
        let ordinary = RemoteCalendar { id: "pf-new".into(), name: "Team".into(), group: "Work".into(), rights: Rights::Edit, ..Default::default() };
        let public = RemoteCalendar {
            id: "pf-new".into(),
            name: "Team".into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            rights: Rights::Read,
            ..Default::default()
        };
        let calendars = if ordinary_first { vec![main, ordinary, public] } else { vec![main, public, ordinary] };
        let applied =
            crate::cmd::remote::apply_calendars(&mut s, &CalendarsDownload { account, complete: true, calendars, ..Default::default() }).unwrap();
        let row = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-new").expect("the folder's id made a calendar");
        assert_ne!(row.group, mailcraft_model::PUBLIC_GROUP, "an ordinary calendar, whatever the order (ordinary first: {ordinary_first})");
        assert_eq!(applied["complete"], json!(false), "the list says a descriptor was refused (ordinary first: {ordinary_first})");
        assert!(
            s.mailbox.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-new"),
            "the pick of a folder the server calls an ordinary calendar is retired, mirror or none (ordinary first: {ordinary_first})"
        );
    }
}

/// A complete public read that leaves an id out is no word about an ordinary calendar's event: a
/// base-less deletion check for it stays pending (#1270 review).
#[test]
fn a_public_read_settles_no_baseless_deletion_check_of_an_ordinary_calendar() {
    use mailcraft_model::remote::{EventChangeKind, EventCheck};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.event_checks.push(EventCheck {
        account,
        kind: EventChangeKind::Delete,
        event: 900,
        remote: "ev-ordinary".into(),
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-h".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(s.mailbox.event_checks.len(), 1, "the check waits for a read of its own calendar");
}

/// The same when the payload leaves its group out: the stored row says the read is a public
/// folder's, so a complete read that leaves an ordinary calendar's id out still settles nothing
/// for it (#1270 review).
#[test]
fn a_public_read_without_a_group_settles_no_baseless_deletion_check_either() {
    use mailcraft_model::remote::{EventChangeKind, EventCheck};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.event_checks.push(EventCheck {
        account,
        kind: EventChangeKind::Delete,
        event: 900,
        remote: "ev-ordinary".into(),
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-h".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(s.mailbox.event_checks.len(), 1, "the check waits for a read of its own calendar");
}

/// A public folder's read can carry its own event by the very id an ordinary calendar's update
/// check waits on, and the folder's copy can match what was sent field for field. That is no
/// answer about the ordinary calendar the write went to — it was never read; the check waits for
/// a read of its own calendar (#1270 review round 26).
#[test]
fn a_public_read_verifies_no_ordinary_update_check_from_a_matching_folder_event() {
    use mailcraft_model::remote::{EventChangeKind, EventCheck, EventFields};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 400,
            origin: Origin { account, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.event_checks.push(EventCheck {
        account,
        kind: EventChangeKind::Update,
        event,
        remote: "ev-x".into(),
        fields: EventFields { title: Some("Standup II".into()), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-h".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-x".into(), title: "Standup II".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.verified, 0, "the folder's copy is no answer for the ordinary calendar's write");
    assert_eq!(s.mailbox.event_checks.len(), 1, "the check waits for a read of its own calendar");
}

/// The guard reads the check's own appointment, not the first copy the account holds under
/// the server's name: when the mirror's copy of the very event stands in the mailbox too — and
/// answers to the read's own calendar — it must not settle the ordinary calendar's write on a
/// field match either (#1270 review round 29).
#[test]
fn a_public_read_verifies_no_ordinary_update_check_though_the_mirror_holds_the_same_event() {
    use mailcraft_model::remote::{EventChangeKind, EventCheck, EventFields};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 460,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        ..Default::default()
    });
    // (Added first so its local number is the lower: the old account-wide lookup walked the
    // events in id order and met the mirror's copy before the ordinary one.)
    s.mailbox
        .add_event(mailcraft_model::Event {
            calendar: 460,
            origin: Origin { account, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let event = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 400,
            origin: Origin { account, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.event_checks.push(EventCheck {
        account,
        kind: EventChangeKind::Update,
        event,
        remote: "ev-x".into(),
        fields: EventFields { title: Some("Standup II".into()), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-h".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-x".into(), title: "Standup II".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.verified, 0, "the mirror's copy of the same name is no answer for the ordinary calendar's write");
    assert_eq!(s.mailbox.event_checks.len(), 1, "the check waits for a read of its own calendar");
}

/// An ordinary read can cache a day of a series as an event of its own while its master stays
/// away. When the master later comes from a public folder's mirror, that day is not the folder's
/// to fold into its series — only an occurrence cached under the mirror's own calendar is
/// (#1270 review round 28). The download is partial, so nothing here turns on absence.
#[test]
fn a_public_master_folds_away_no_day_cached_on_an_ordinary_calendar() {
    use mailcraft_model::remote::{RemoteEvent, RemoteEventKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-m".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 460,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    let day = |calendar: u64, id: &str| mailcraft_model::Event {
        calendar,
        origin: Origin { account, id: id.into(), series: "s-1".into(), ..Default::default() },
        start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
        end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
        ..Default::default()
    };
    let ordinary_day = s.mailbox.add_event(day(400, "s-1-d1")).unwrap();
    let mirror_day = s.mailbox.add_event(day(460, "s-1-d2")).unwrap();
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-m".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: 1,
        to: 2_000_000_000,
        complete: false,
        events: vec![RemoteEvent {
            id: "s-1".into(),
            title: "Standup".into(),
            start: 1_782_892_800,
            end: 1_782_896_400,
            kind: RemoteEventKind::SeriesMaster,
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    // The ordinary calendar's day stands: its own read, or the owner, decides what becomes of it.
    assert_eq!(s.mailbox.event(ordinary_day).map(|e| e.calendar), Some(400), "the ordinary day survives the mirror's series");
    // The mirror's own day folds into the series that arrived beside it.
    assert!(s.mailbox.event(mirror_day).is_none(), "the mirror's own day is absorbed by its series");
    assert!(s.mailbox.events.values().any(|e| e.origin.id == "s-1" && e.calendar == 460), "the series itself stands under the mirror's row");
}

/// The control: a read of the ordinary calendar the check was sent to settles it as before —
/// the guard above holds public reads out, not the calendar's own reads (#1270 review round 26).
#[test]
fn an_ordinary_read_still_verifies_the_update_check_a_public_read_must_not() {
    use mailcraft_model::remote::{EventChangeKind, EventCheck, EventFields};
    let (mut s, account) = session();
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 400,
            origin: Origin { account, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.event_checks.push(EventCheck {
        account,
        kind: EventChangeKind::Update,
        event,
        remote: "ev-x".into(),
        fields: EventFields { title: Some("Standup II".into()), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "work".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "ev-x".into(), title: "Standup II".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.verified, 1, "the calendar's own read answers for its own write");
    assert!(s.mailbox.event_checks.is_empty(), "and the check is done");
}

/// Repair can leave two picked calendars of one account under one local number. Closing the
/// first can't tell its cached appointments from the open pick's: the named copies leave with
/// the closed pick — the open book reads its own again — while an appointment the server never
/// named is the mailbox's own work and moves to a calendar of the mailbox's own before the
/// number narrows (#1270 review round 26).
#[test]
fn closing_one_of_two_picks_sharing_a_number_clears_the_ambiguous_cache() {
    let (mut s, account) = session();
    for id in ["pf-a", "pf-b"] {
        s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
            id: id.into(),
            name: format!("{id} days"),
            kind: PublicFolderKind::Calendar,
        });
    }
    let mirror = |remote: &str| Calendar {
        id: 46,
        name: format!("{remote} days"),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: remote.into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.calendars.push(mirror("pf-a"));
    s.mailbox.calendars.push(mirror("pf-b"));
    let a = s
        .mailbox
        .add_event(mailcraft_model::Event { calendar: 46, origin: Origin { account, id: "e-a".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let b = s
        .mailbox
        .add_event(mailcraft_model::Event { calendar: 46, origin: Origin { account, id: "e-b".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let local = s.mailbox.add_event(mailcraft_model::Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-a"})).unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-a"), "the closed pick's row goes");
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-b"), "the open pick stands");
    assert!(s.mailbox.event(a).is_none(), "the closed pick's cached appointment goes");
    assert!(s.mailbox.event(b).is_none(), "and the open pick's cache from the shared number — its next read brings it back");
    let kept = s.mailbox.event(local).expect("the appointment the server never named stands");
    assert_ne!(kept.calendar, 46, "and it leaves the shared number");
    assert_ne!(
        s.mailbox.calendar(kept.calendar).map(|c| c.group.clone()).unwrap_or_default(),
        mailcraft_model::PUBLIC_GROUP,
        "it lands on a calendar of the mailbox's own"
    );
    // (The open pick's next read has its appointment back, #2754.)
    let mut next = result(account, None, true);
    let row = next.calendars.as_mut().unwrap().calendars.iter_mut().find(|c| c.id == "pf-holidays").unwrap();
    (row.id, row.name) = ("pf-b".into(), "pf-b days".into());
    let read = next.events.iter_mut().find(|e| e.calendar == "pf-holidays").unwrap();
    read.calendar = "pf-b".into();
    read.events[0].id = "e-b".into();
    next.public_selection = s.public_closes.number();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &next).unwrap();
    let open = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-b").unwrap().id;
    let held: Vec<&str> = s.mailbox.events.values().filter(|e| e.calendar == open).map(|e| e.origin.id.as_str()).collect();
    assert_eq!(held, ["e-b"], "the next read has the open pick whole");
    assert!(s.mailbox.event(local).is_some(), "and the mailbox's own appointment still stands");
}

/// With an ordinary calendar of the account under that number as well, a copy may be that
/// calendar's: it stays when one of the two picks closes, and so does one naming no account beside
/// a calendar of the mailbox's own. Another account's waiting deletion stays too (CodeRabbit on
/// #3184).
#[test]
fn closing_one_of_two_picks_keeps_what_an_ordinary_calendar_may_own() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    // (Whether the ordinary calendar is the picks' account's or the mailbox's, and whether the other
    // pick is there.)
    for (theirs, both) in [(true, true), (false, true), (false, false)] {
        let (mut s, account) = session();
        let ews = json!({"url": "https://exchange.example.org/EWS/Exchange.asmx"});
        let other = s.run("account.add", &json!({"email": "bo@example.org", "kind": "exchange", "ews": ews})).unwrap()["id"].as_u64().unwrap();
        let named = |account: u64, id: &str| Origin { account, id: id.into(), ..Default::default() };
        for id in ["pf-a", "pf-b"] {
            let folder = PublicFolder { id: id.into(), name: id.into(), kind: PublicFolderKind::Calendar };
            s.mailbox.account_mut(account).unwrap().opened_public.push(folder);
            let group = mailcraft_model::PUBLIC_GROUP.into();
            s.mailbox.calendars.push(Calendar { id: 46, group, rights: Rights::Read, origin: named(account, id), ..Default::default() });
        }
        let origin = if theirs { named(account, "own-work") } else { Origin::default() };
        s.mailbox.calendars.push(Calendar { id: 46, name: "Work".into(), origin, ..Default::default() });
        let mut add = |origin: Origin| s.mailbox.add_event(Event { calendar: 46, origin, ..Default::default() }).unwrap();
        let (copy, nobodys) = (add(named(account, "ev")), add(named(0, "ev-0")));
        for (event, owner) in [(998, other), (999, account)] {
            let base = Event { id: event, calendar: 46, origin: named(owner, "ev-gone"), ..Default::default() };
            let base = Some(Box::new(base));
            s.mailbox.event_changes.push(EventChange { account: owner, kind: EventChangeKind::Delete, event, base, ..Default::default() });
        }
        s.mailbox.calendars.retain(|c| both || c.origin.id != "pf-b");
        if !both {
            s.mailbox.account_mut(account).unwrap().opened_public.retain(|o| o.id != "pf-b");
        }
        s.run("publicFolders.close", &json!({"account": account, "id": "pf-a"})).unwrap();
        assert_eq!(s.mailbox.event(copy).is_some(), theirs, "theirs: {theirs}, both: {both}");
        assert!(s.mailbox.event(nobodys).is_some(), "theirs: {theirs}, both: {both}");
        let left: Vec<u64> = s.mailbox.event_changes.iter().map(|c| c.event).collect();
        assert_eq!(left, if both { vec![998, 999] } else { vec![998] }, "theirs: {theirs}, both: {both}");
    }
}

/// A repaired file can hold a picked mirror and an ordinary row under one number, account and
/// remote id. A complete inventory that leaves the ordinary calendar out removes that row alone:
/// the mirror and its cached appointments stand (#1270 review).
#[test]
fn an_inventory_that_drops_an_ordinary_calendar_keeps_the_mirror_beside_it() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-x".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    for (group, rights) in [(mailcraft_model::PUBLIC_GROUP, Rights::Read), ("", Rights::Edit)] {
        s.mailbox.calendars.push(Calendar {
            id: 700,
            name: "Team".into(),
            group: group.into(),
            rights,
            origin: Origin { account, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
    }
    let cached = s
        .mailbox
        .add_event(Event { calendar: 700, origin: Origin { account, id: "ev-c".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload {
            account,
            complete: true,
            calendars: vec![RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() }],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 700 && c.group == mailcraft_model::PUBLIC_GROUP), "the mirror of the picked folder stands");
    assert!(s.mailbox.event(cached).is_some(), "and its cached appointment");
    assert!(s.mailbox.calendars.iter().all(|c| !(c.id == 700 && c.group.is_empty())), "the ordinary row the inventory left out goes");
}

/// The same folder id picked as a calendar (a refreshed listing changed its kind) is no pick of
/// an address book: a late contacts result for it makes neither the book nor its contacts
/// (#1270 review).
#[test]
fn a_late_contacts_result_needs_a_pick_of_an_address_book() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-phones".into(),
        name: "Phone list".into(),
        kind: PublicFolderKind::Calendar,
    });
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(s.mailbox.contact_folders.iter().all(|f| f.owner != FolderOwner::Public), "no public address book was made for a pick of a calendar");
    assert!(s.mailbox.contacts.values().all(|c| c.origin.id != "c-1"), "and none of its contacts");
    // (A pick of the address book takes the same result in.)
    let owner = s.mailbox.account_mut(account).unwrap();
    owner.opened_public.clear();
    owner.opened_public.push(PublicFolder { id: "pf-phones".into(), name: "Phone list".into(), kind: PublicFolderKind::Contacts });
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    assert!(s.mailbox.contact_folders.iter().any(|f| f.owner == FolderOwner::Public && f.remote == "pf-phones"), "the picked book comes in");
}

/// A step taken before the folder's first download holds the pick alone, no mirror. When a sync
/// since has found the folder ordinary and taken the pick away, undoing the step doesn't reopen
/// the pick (#1270 review).
#[test]
fn a_step_before_the_first_download_does_not_reopen_a_pick_the_sync_removed() {
    use mailcraft_model::{AccountKind, Mailbox};
    let mut before = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    before.accounts.push(a);
    // (No mirror yet: the folder was picked, and nothing has been read.)
    let mut now = before.clone();
    now.account_mut(1).unwrap().opened_public.clear();
    now.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mut out = before.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.is_empty(), "the pick the sync removed stays removed: {:?}", out.account(1).unwrap().opened_public);
}

/// The undo trim takes a mirror's row under a number another account's calendar shares, and the
/// cached appointments that name the mirror's account with it; the sharer's own stay
/// (#1270 review).
#[test]
fn the_undo_trim_takes_the_mirror_s_attributable_appointments_and_not_the_sharer_s() {
    use mailcraft_model::{Event, Mailbox};
    let mut out = Mailbox::default();
    for (id, email) in [(1u64, "ada@example.org"), (2, "bob@example.org")] {
        let mut a = Account { id, email: email.into(), kind: mailcraft_model::AccountKind::Exchange, ..Default::default() };
        if id == 1 {
            a.opened_public.push(PublicFolder { id: "pf-q".into(), name: "Q".into(), kind: PublicFolderKind::Calendar });
        }
        out.accounts.push(a);
    }
    for id in 1..=199u64 {
        out.calendars.push(Calendar {
            id,
            name: format!("Own {id}"),
            origin: Origin { account: 1, id: format!("own-{id}"), ..Default::default() },
            ..Default::default()
        });
    }
    out.calendars.push(Calendar {
        id: 500,
        name: "Mirror".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-q".into(), ..Default::default() },
        ..Default::default()
    });
    out.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        origin: Origin { account: 2, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let event =
        |account: u64, id: &str| Event { calendar: 500, origin: Origin { account, id: id.into(), ..Default::default() }, ..Default::default() };
    let theirs = out.add_event(event(1, "ev-m")).unwrap();
    let work = out.add_event(event(2, "ev-w")).unwrap();
    let ambiguous = out.add_event(event(0, "")).unwrap();
    assert!(out.calendars.len() > crate::cmd::remote::MAX_CALENDARS, "the table is overfull");
    let now = out.clone();
    let (merged, _said) = crate::undo::keep_in_step(out, &crate::undo::Touched::default(), &now, mailcraft_i18n::Lang::English);
    assert!(merged.calendars.iter().all(|c| c.origin.id != "pf-q" || c.group != "Public Folders"), "the mirror gave up the place");
    assert!(merged.event(theirs).is_none(), "its cached appointment went with it");
    assert!(merged.event(work).is_some(), "the sharer's own stays");
    assert!(merged.event(ambiguous).is_some(), "and one whose owner can't be told");
    assert!(merged.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-q"), "the pick stays");
}

/// Undoing a sign-in change: the ordinary calendar under the picked folder's id came from the new
/// sign-in's sync — it is no conversion of the old sign-in's pick. The undo keeps the pick, its
/// mirror and its cached appointment, and leaves the new sign-in's calendar out (#1270 review).
#[test]
fn undoing_a_sign_in_change_keeps_the_old_sign_ins_pick_and_its_mirror() {
    use mailcraft_model::{AccountKind, Event, Mailbox};
    let url = || mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
    let mut base = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ews: Some(url()), ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    base.accounts.push(a);
    base.calendars.push(Calendar {
        id: 5,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let mirrored =
        base.add_event(Event { calendar: 5, origin: Origin { account: 1, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    // (The account was re-signed at the same server under another name, and the new sign-in's
    // first sync found the folder as an ordinary calendar and took the pick away there.)
    let mut turned = base.clone();
    {
        let acc = turned.account_mut(1).unwrap();
        acc.email = "bob@example.org".into();
        acc.ews = Some(mailcraft_model::EwsServer {
            url: "https://exchange.example.org/EWS/Exchange.asmx".into(),
            username: "bob@example.org".into(),
            ..Default::default()
        });
        acc.opened_public.clear();
    }
    turned.calendars.clear();
    turned.calendars.push(Calendar {
        id: 77,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    turned.add_event(Event { calendar: 77, origin: Origin { account: 1, id: "ev-2".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let mut out = base.clone();
    crate::cmd::public_folders::run_public_stay(&mut out, &turned, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().any(|o| o.id == "pf-x"), "the old sign-in's pick is no conversion of the new one's sync");
    assert!(out.calendar(5).is_some(), "and its mirror stands");
    assert!(out.event(mirrored).is_some(), "with its cached appointment");
    assert!(out.calendar(77).is_none(), "the new sign-in's ordinary calendar isn't carried into the old sign-in's mailbox");
}

/// The undo merge replaces the subscriptions with `now`'s: a subscribed calendar the sync removed
/// since the snapshot frees its place, and the ordinary calendar a conversion made takes it — the
/// table counts as the merge will leave it, not as the snapshot holds it (#1270 review).
#[test]
fn an_undo_gives_a_conversion_the_place_a_removed_subscription_frees() {
    use mailcraft_model::{AccountKind, Mailbox};
    let mut out = Mailbox::default();
    let mut a = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    out.accounts.push(a);
    for id in 1..=199u64 {
        out.calendars.push(Calendar {
            id,
            name: format!("Own {id}"),
            origin: Origin { account: 1, id: format!("own-{id}"), ..Default::default() },
            ..Default::default()
        });
    }
    out.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: "Public Folders".into(),
        rights: Rights::Read,
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    out.calendars.push(Calendar { id: 900, name: "Feed".into(), subscription: Some(Default::default()), ..Default::default() });
    assert_eq!(out.calendars.len(), crate::cmd::remote::MAX_CALENDARS + 1, "the table is one over the limit");
    // (The sync since: the subscription is gone from the server, and the picked folder came back
    // as an ordinary calendar under a number of its own.)
    let mut now = out.clone();
    now.account_mut(1).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 500 && c.id != 900);
    now.calendars.push(Calendar {
        id: 1000,
        name: "Team".into(),
        origin: Origin { account: 1, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    crate::cmd::public_folders::run_public_stay(&mut out, &now, &crate::undo::Touched::default());
    assert!(out.account(1).unwrap().opened_public.iter().all(|o| o.id != "pf-x"), "the flip is taken at");
    assert!(out.calendar(500).is_none(), "the mirror gives its place up");
    assert!(out.calendar(1000).is_some(), "the conversion takes the place the freed subscription leaves");
}

/// A picked address book is no public-calendar pick: an ordinary event download under its folder
/// id isn't held back for a descriptor the pick can never bring — it becomes the ordinary
/// calendar the download describes, just as it does where nothing is picked (#1270 review).
#[test]
fn a_picked_address_book_does_not_block_an_ordinary_download_under_its_id() {
    let ordinary_run = |s: &mut Session, account: u64| {
        let mut run = result(account, None, false);
        run.events.push(EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-phones".into(),
            from: 1,
            to: 2_000_000_000,
            complete: true,
            events: vec![RemoteEvent { id: "ev-9".into(), title: "Stand-up".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
            ..Default::default()
        });
        crate::cmd::ews_directory::apply_ews_directory(s, &run).unwrap()
    };
    // (With the address book picked: the pick says nothing of a calendar of that id.)
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-phones".into(),
        name: "Phone list".into(),
        kind: PublicFolderKind::Contacts,
    });
    let applied = ordinary_run(&mut s, account);
    assert_eq!(applied["refused"], 0, "the book pick is no calendar pick: {applied}");
    assert!(
        s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-phones" && c.group != mailcraft_model::PUBLIC_GROUP),
        "the ordinary calendar the download describes stands beside the picked book"
    );
    assert!(s.mailbox.events.values().any(|e| e.origin.account == account && e.origin.id == "ev-9"), "and its appointment");
    // (The pair: the very same download for an account that picks nothing is taken in the same way.)
    let (mut plain, account) = session();
    let applied = ordinary_run(&mut plain, account);
    assert_eq!(applied["refused"], 0, "{applied}");
    assert!(plain.mailbox.events.values().any(|e| e.origin.account == account && e.origin.id == "ev-9"));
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
    apply_browse(&mut s, result(account, Some(rows), false));
    let listed = s.run("publicFolders.listed", &json!({"account": account})).unwrap();
    assert_eq!(listed["folders"][0]["name"], marked("00000001"), "{listed}");
    assert_eq!(listed["folders"][1]["name"], marked("00000002"), "{listed}");
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-b"})).unwrap();
    assert!(s.mailbox.account(account).is_some_and(|a| a.opened_public.iter().any(|o| o.id == "pf-b")), "the pick opens by id, not by name");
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

/// Closing a book whose foreign contact's owner account is gone: that account can take nothing,
/// and the book is being removed under it — the contact stays in the mailbox as the mailbox's
/// own local one, rather than sitting on the removed book's id and being cut loose from its
/// server at the next load (#1270 review round 21).
#[test]
fn closing_a_book_keeps_a_foreign_contact_local_when_no_account_can_take_it() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::ContactFolder;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-book".into(),
        name: "Phones".into(),
        kind: PublicFolderKind::Contacts,
    });
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let foreign =
        s.mailbox.add_contact(Contact { folder: 60, origin: Origin { account: 999, id: "c-b".into(), ..Default::default() }, ..Default::default() });
    crate::cmd::public_folders::forget(&mut s.mailbox, account, "pf-book").unwrap();
    let kept = s.mailbox.contact(foreign).expect("the contact of a gone account stays in the mailbox");
    assert_eq!(kept.folder, 0, "it sits in the local folder now: {}", kept.folder);
    assert_eq!(kept.origin.account, 0, "it names no account's server any more: {:?}", kept.origin);
    assert!(kept.origin.id.is_empty(), "and no server id: {:?}", kept.origin);
}

/// A public mirror and an ordinary appointment can carry one and the same name the server gives
/// them. A complete ordinary read used to index both copies: it kept the mirror's in `known` and
/// put its own calendar's into `extra` — and the sweep removed that one without the waiting
/// change's protection, the next run dropping the edit queued for it as naming no event. An
/// ordinary read now indexes ordinary rows only: both calendars keep their event, and the queued
/// edit waits on (#1270 review round 27).
#[test]
fn an_ordinary_read_leaves_the_mirror_copy_of_a_matching_event_to_its_mirror() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 401,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    // (The local title differs from the server's: a merge that fell through to the download's
    // replacement, ignoring the waiting edit, would change the title this test checks
    // (#1270 review round 29).)
    let work = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 400,
            origin: Origin { account, id: "s-x".into(), ..Default::default() },
            title: "Standup II".into(),
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    let mirror = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 401,
            origin: Origin { account, id: "s-x".into(), ..Default::default() },
            title: "Standup".into(),
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    // (An unsent edit of the ordinary calendar's copy.)
    s.mailbox.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Update,
        event: work,
        remote: "s-x".into(),
        base: Some(Box::new(mailcraft_model::Event { id: work, calendar: 400, title: "Standup".into(), ..Default::default() })),
        ..Default::default()
    });
    // (A complete ordinary read of Work naming s-x — the mirror's copy answers to nobody here.)
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "work".into(),
        from: 0,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "s-x".into(), title: "Standup".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.removed, 0, "the ordinary read sweeps nothing of the mirror's name space: {:?}", merged.removed);
    assert!(s.mailbox.event(work).is_some(), "Work keeps its appointment, the mirror's copy is no extra of it: {:?}", s.mailbox.event(work));
    assert!(s.mailbox.event(mirror).is_some(), "and the mirror keeps its copy for the mirror's own read to answer for");
    assert_eq!(
        s.mailbox.event(work).map(|e| e.calendar),
        Some(400),
        "the ordinary appointment stays on Work: {:?}",
        s.mailbox.event(work).map(|e| e.calendar)
    );
    assert_eq!(
        s.mailbox.event(mirror).map(|e| e.calendar),
        Some(401),
        "and the mirror's copy stays on the mirror: {:?}",
        s.mailbox.event(mirror).map(|e| e.calendar)
    );
    assert!(
        s.mailbox.event(work).is_some_and(|e| e.title == "Standup II"),
        "the waiting edit outranks the download, whose copy is the server's older title: {:?}",
        s.mailbox.event(work).map(|e| e.title.clone())
    );
    assert!(s.mailbox.event_changes.iter().any(|c| c.event == work && c.kind == EventChangeKind::Update), "and the edit still waits for the server");
}

/// The wrapper admits a group-less download once an ordinary row of the name stands — and the
/// merge's shared-number guard resolves the row the same way `calendar_for` does: the mirror
/// stored first, sharing its number with a third calendar, must not refuse the download before
/// the resolution can reach the ordinary row of its own (#1270 review round 29).
#[test]
fn an_ungrouped_download_beside_a_shared_mirror_takes_the_ordinary_row() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "F".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    // (The mirror stands first and shares its number with an unrelated calendar; the ordinary
    // row of the same server name has a number of its own.)
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "F".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Unrelated".into(),
        origin: Origin { account, id: "elsewhere".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 47,
        name: "Team".into(),
        origin: Origin { account, id: "F".into(), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "F".into(),
        from: 0,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "e-1".into(), title: "Standup".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.calendar, 47, "the download joins the ordinary row, as the wrapper's word promised");
    assert_eq!(s.mailbox.events.values().filter(|e| e.calendar == 47).count(), 1, "and its day lands on the ordinary row");
    assert_eq!(s.mailbox.events.values().filter(|e| e.calendar == 46).count(), 0, "not on the mirror's number");
}

/// The number a Microsoft calendar shares with an ordinary Exchange row is nobody's mirror
/// question: the repair keeps a Microsoft group as the ordinary group it is, and three rows
/// can't split between two accounts — there is no public folder to close, so the refusal would
/// give the owner no way forward. Only a label standing on an account that can have mirrors
/// defers the download (#1270 review round 33).
#[test]
fn a_microsoft_row_named_public_folders_shares_no_mirrors_number() {
    use mailcraft_model::{Account, AccountKind};
    let (mut s, account) = session();
    s.mailbox.accounts.push(Account {
        id: 900,
        name: "Graph".into(),
        email: "graph@example.org".into(),
        kind: AccountKind::Microsoft,
        ..Default::default()
    });
    // (A repaired file: the ordinary Work and a Microsoft calendar that came in under a group
    // of the same name as our public label, both under one local number.)
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Trips".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account: 900, id: "ms-trips".into(), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "work".into(),
        group: "My Calendars".into(),
        from: 0,
        to: 2_000_000_000,
        complete: true,
        events: vec![RemoteEvent { id: "e-1".into(), title: "Standup".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(merged.calendar, 500, "the Work read merges onto its own row: the Microsoft label shares the number, not the mirror's question");
    assert_eq!(s.mailbox.events.values().filter(|e| e.calendar == 500 && e.origin.account == account).count(), 1, "and its day stands");
}

/// Work and a mirror sharing one number leaves the events under it indistinguishable — Work's
/// own appointment and the mirror's copy answer to the same number, and the read that would
/// resolve to Work is refused over the shared number. A download for the run's own third
/// calendar, of its own exclusive number, must therefore neither replace an event off the
/// mixed number into its calendar nor sweep one away with a "gone": the mirror's read answers
/// for that number, and the refused Work read answers for its own (#1270 review round 33).
#[test]
fn an_ordinary_read_leaves_the_events_on_a_mixed_number_alone() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 501,
        name: "Away".into(),
        origin: Origin { account, id: "away".into(), ..Default::default() },
        ..Default::default()
    });
    let on_mixed = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 500,
            origin: Origin { account, id: "s-x".into(), ..Default::default() },
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    let swept = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 500,
            origin: Origin { account, id: "s-y".into(), ..Default::default() },
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    // (The same server name also stands on Away's own, unshared number: the read's gone word
    // is that one's to answer for, and only that one's.)
    let on_away = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 501,
            origin: Origin { account, id: "s-y".into(), ..Default::default() },
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    // (The Away calendar's own read: it names s-x as one of its days and the server says it
    // has s-y no longer - the mixed number's copies are neither to answer for. The read isn't
    // complete, so the only removal it may make is the one its gone list names.)
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "away".into(),
        group: "My Calendars".into(),
        from: 0,
        to: 2_000_000_000,
        complete: false,
        events: vec![RemoteEvent { id: "s-x".into(), title: "Standup".into(), start: 1_782_892_800, end: 1_782_896_400, ..Default::default() }],
        gone: vec!["s-y".into()],
        ..Default::default()
    };
    crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert_eq!(
        s.mailbox.event(on_mixed).map(|e| e.calendar),
        Some(500),
        "the event on the mixed number is not replaced onto the read's own calendar"
    );
    assert!(s.mailbox.event(swept).is_some(), "and the number's other event stands over the gone of another calendar's read");
    assert!(s.mailbox.event(on_away).is_none(), "the gone list's word does remove the read's own calendar's copy");
    // (The mixed number holds the server name unindexed: the read's copy comes in on its own
    // calendar beside it, not dropped and not moving the cached one.)
    let imported = s.mailbox.events.values().filter(|e| e.origin.account == account && e.origin.id == "s-x" && e.calendar == 501).count();
    assert_eq!(imported, 1, "the read's own copy of s-x stands on 501 beside the mixed number's");
}

/// The same line the ordinary read's index holds, the explicit removal holds too: an ordinary
/// download whose server says a name is gone removes its own calendar's copy — a mirror's copy
/// of the same server name stands under the mirror's number and waits for the mirror's own
/// answer (#1270 review round 29).
#[test]
fn an_ordinary_gone_leaves_the_mirror_copy_of_the_same_name_to_its_mirror() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-h".into(),
        name: "Team".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 400,
        name: "Work".into(),
        origin: Origin { account, id: "work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 401,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-h".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    let work = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 400,
            origin: Origin { account, id: "s-x".into(), ..Default::default() },
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    let mirror = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 401,
            origin: Origin { account, id: "s-x".into(), ..Default::default() },
            start: mailcraft_time::DateTime::from_timestamp(1_782_892_800, 0),
            end: mailcraft_time::DateTime::from_timestamp(1_782_896_400, 0),
            ..Default::default()
        })
        .unwrap();
    // (A complete ordinary read of Work that says the server no longer has s-x.)
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "work".into(),
        from: 0,
        to: 2_000_000_000,
        complete: true,
        gone: vec!["s-x".into()],
        ..Default::default()
    };
    let merged = crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).unwrap();
    assert!(s.mailbox.event(work).is_none(), "the ordinary calendar's copy goes with the server's word");
    assert!(s.mailbox.event(mirror).is_some(), "the mirror's copy of the same name is not the ordinary read's to remove: {:?}", merged.removed);
    assert_eq!(merged.removed, 1, "and exactly the one copy left: {:?}", merged.removed);
}

/// A padded public label is the label: a download that says so of a folder the owner never
/// showed is refused like the plainly-labeled one, and raises no calendar from the dead — the
/// pick is the only word that a folder is shown (#1270 review round 28).
#[test]
fn a_padded_public_label_for_an_unshown_folder_is_refused_like_the_plain_one() {
    let (mut s, account) = session();
    let download = EventsDownload {
        account,
        email: "ada@example.org".into(),
        calendar: "pf-holidays".into(),
        group: " Public Folders ".into(),
        from: 1_791_710_000,
        to: 1_791_880_000,
        complete: true,
        events: Vec::new(),
        ..Default::default()
    };
    assert!(crate::cmd::remote::merge_events(&mut s.mailbox, &download, &|_| 0).is_err(), "the padded label is the label");
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "no row raised from the dead");
}

/// The same padded label inside a run's answer: the calendar descriptor of a folder the owner
/// doesn't show says `" Public Folders "`, and the events download that follows it leaves the
/// group out. The closure check reads the group word the merge reads, so the pair raises
/// nothing: the descriptor is passed over and the group-less events stay out instead of
/// settling on an ordinary row for the closed folder (#1270 review round 31).
#[test]
fn a_padded_descriptor_and_group_less_events_do_not_raise_a_closed_public_calendar() {
    let (mut s, account) = session();
    let answer = EwsDirectoryResult {
        account,
        email: "ada@example.org".into(),
        calendars: Some(CalendarsDownload {
            account,
            email: "ada@example.org".into(),
            complete: true,
            calendars: vec![
                RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() },
                RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: " Public Folders ".into(),
                    rights: Rights::Read,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        events: vec![EventsDownload {
            account,
            email: "ada@example.org".into(),
            calendar: "pf-holidays".into(),
            group: String::new(),
            from: 1_791_710_000,
            to: 1_791_880_000,
            complete: true,
            events: vec![RemoteEvent { id: "ev-9".into(), title: "Late".into(), start: 1_791_750_000, end: 1_791_753_600, ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &answer).unwrap();
    assert!(
        s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"),
        "the closed folder is neither raised by the padded descriptor nor by its events"
    );
    assert!(s.mailbox.events.values().all(|e| e.origin.id != "ev-9"), "the late appointment stays out");
}

/// A book read from a public folder whose pick the owner doesn't hold: the merge asked on its
/// own refuses it, as the events merge refuses a closed calendar — closing the pick is the
/// owner's word that the book is done with, and a payload that arrives late must not raise it
/// and fill it again (#1270 review round 28).
#[test]
fn a_contacts_download_for_an_unshown_public_book_is_refused() {
    use mailcraft_model::contact_sync::{FolderOwner, RemoteContactFolder};
    let (mut s, account) = session();
    // (The calendar half is shown; the Contacts pick "pf-phones" the payload names is not.)
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let download = mailcraft_model::remote::ContactsDownload {
        account,
        email: "ada@example.org".into(),
        folder: Some(RemoteContactFolder { id: "pf-phones".into(), name: "Phone list".into(), owner: FolderOwner::Public, ..Default::default() }),
        ..Default::default()
    };
    let refused = super::super::contacts_remote::merge_contacts(&mut s.mailbox, &download).expect_err("no pick, no book");
    assert!(refused.to_string().contains("public address book"), "{refused}");
    assert!(s.mailbox.contact_folders.iter().all(|f| f.remote != "pf-phones"), "the book was not raised");
}

/// Undoing an unrelated step over a full calendar table: the ordinary row the sync made of a
/// converted folder fits nowhere — not in the table, and the rows it would retire free too
/// little — so the replacement is refused whole. The old row and its appointments stay where
/// they are: an appointment must never follow a number no row holds after the undo (#1270
/// review round 28).
#[test]
fn an_ordinary_replacement_that_does_not_fit_keeps_the_old_row_and_its_events() {
    use crate::undo::Touched;
    use mailcraft_model::subscription::Subscription;
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (s, account) = session();
    let mut out = s.mailbox.clone();
    {
        let a = out.account_mut(account).unwrap();
        a.opened_public.push(PublicFolder { id: "pf-m".into(), name: "Merged".into(), kind: PublicFolderKind::Calendar });
    }
    for n in 0..max - 1 {
        out.calendars.push(Calendar { id: 1000 + n as u64, name: format!("Own {n}"), ..Default::default() });
    }
    out.calendars.push(Calendar {
        id: 500,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    let kept = out
        .add_event(mailcraft_model::Event {
            calendar: 500,
            origin: Origin { account, id: "ev-m".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    // (The current mailbox: the pick is gone, the sync's ordinary row stands, and a calendar
    // subscribed since the snapshot eats the place the old row would free.)
    let mut now = out.clone();
    now.account_mut(account).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 500);
    now.calendars.push(Calendar {
        id: 510,
        name: "Subscribed".into(),
        origin: Origin { account, id: "sub-1".into(), ..Default::default() },
        subscription: Some(Subscription::default()),
        ..Default::default()
    });
    now.calendars.push(Calendar {
        id: 600,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    super::run_public_stay(&mut out, &now, &Touched::default());
    assert!(out.account(account).is_some_and(|a| a.opened_public.iter().all(|o| o.id != "pf-m")), "the conversion stays undone");
    assert!(out.calendars.iter().any(|c| c.id == 500 && c.origin.id == "pf-m"), "the old ordinary row stands: the replacement fits nowhere");
    assert!(out.calendars.iter().all(|c| c.id != 600), "and the replacement never lands half-way");
    assert_eq!(out.events.get(&kept).map(|e| e.calendar), Some(500), "the appointment keeps its calendar");
}

/// The same table full, but here the retiring row is the old row of the replacement's own
/// folder: the replacement makes its own room, so no other calendar has to give up its place.
/// Counting the eviction before the retirement evicted the unrelated removal all the same, and
/// the undo handed back one row short of what replacing alone leaves (#1270 review round 32).
#[test]
fn an_ordinary_replacement_that_makes_its_own_room_evicts_no_other_row() {
    use crate::undo::Touched;
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (s, account) = session();
    let mut out = s.mailbox.clone();
    {
        let a = out.account_mut(account).unwrap();
        a.opened_public.push(PublicFolder { id: "pf-m".into(), name: "Merged".into(), kind: PublicFolderKind::Calendar });
    }
    for n in 0..max - 3 {
        out.calendars.push(Calendar { id: 1000 + n as u64, name: format!("Own {n}"), ..Default::default() });
    }
    // (A calendar the sync removed since the snapshot: safe to evict, and needed by nobody.)
    out.calendars.push(Calendar {
        id: 700,
        name: "Removed".into(),
        origin: Origin { account, id: "sec-x".into(), ..Default::default() },
        ..Default::default()
    });
    out.calendars.push(Calendar {
        id: 500,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    let kept = out
        .add_event(mailcraft_model::Event {
            calendar: 500,
            origin: Origin { account, id: "ev-m".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    assert_eq!(out.calendars.len(), max, "the table is full");
    // (The current mailbox: the pick is gone, the sync's ordinary row stands, and the unrelated
    // calendar the sync removed is gone from the live table too.)
    let mut now = out.clone();
    now.account_mut(account).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 500 && c.id != 700);
    now.calendars.push(Calendar {
        id: 600,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    super::run_public_stay(&mut out, &now, &Touched::default());
    assert!(out.calendars.iter().any(|c| c.id == 700), "the unrelated removal keeps its place: the replacement retires a row of its own");
    assert!(out.calendars.iter().any(|c| c.id == 600 && c.origin.id == "pf-m"), "the replacement lands");
    assert!(out.calendars.iter().all(|c| c.id != 500), "the old row it retires is gone");
    assert_eq!(out.calendars.len(), max, "and the table keeps its fullness");
    assert_eq!(out.events.get(&kept).map(|e| e.calendar), Some(600), "the appointment follows the new number");
}

/// Past a full table one eviction frees no fit: the replacement stays out and the eviction
/// would have cost a calendar for nothing — the removal keeps its place and the table keeps
/// its rows (#1270 review round 33).
#[test]
fn an_over_full_table_evicts_nothing_for_a_replacement_that_cannot_fit() {
    use crate::undo::Touched;
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (s, account) = session();
    let mut out = s.mailbox.clone();
    {
        let a = out.account_mut(account).unwrap();
        a.opened_public.push(PublicFolder { id: "pf-m".into(), name: "Merged".into(), kind: PublicFolderKind::Calendar });
    }
    for n in 0..max - 2 {
        out.calendars.push(Calendar { id: 1000 + n as u64, name: format!("Own {n}"), ..Default::default() });
    }
    // (A calendar the sync removed since the snapshot: the only row eviction could take.)
    out.calendars.push(Calendar {
        id: 700,
        name: "Removed".into(),
        origin: Origin { account, id: "sec-x".into(), ..Default::default() },
        ..Default::default()
    });
    out.calendars.push(Calendar { id: 800, name: "Local".into(), ..Default::default() });
    // (One row past the cap, and no old row of the folder to retire: retiring nothing, the
    // freed place still leaves the table full.)
    assert_eq!(out.calendars.len(), max + 1);
    let mut now = out.clone();
    now.account_mut(account).unwrap().opened_public.clear();
    now.calendars.retain(|c| c.id != 700);
    now.calendars.push(Calendar {
        id: 600,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    super::run_public_stay(&mut out, &now, &Touched::default());
    assert!(out.calendars.iter().any(|c| c.id == 700), "the removal keeps its place: one eviction fits nothing here");
    assert!(out.calendars.iter().all(|c| c.id != 600), "and the replacement stays out — the table has no place for it");
    assert_eq!(out.calendars.len(), max + 1, "the table keeps every row it had");
    // (The pick retired with the sync all the same: the flip happened, whatever the calendar
    // table could hold afterwards (#1270 review round 34).)
    assert!(out.account(account).unwrap().opened_public.iter().all(|o| o.id != "pf-m"), "the pick stays retired though the replacement can't fit");
}

/// A table more than one row past the cap needs as many safe evictions as the replacement
/// lacks places — an equality guard that fired at one row past alone skipped the replacement
/// wherever the snapshot sat two or more rows over, and its downloaded appointments never
/// carried over (#1270 review round 34).
#[test]
fn an_over_full_table_evicts_exactly_the_places_the_replacement_needs() {
    use crate::undo::Touched;
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (s, account) = session();
    let mut out = s.mailbox.clone();
    {
        let a = out.account_mut(account).unwrap();
        a.opened_public.push(PublicFolder { id: "pf-m".into(), name: "Merged".into(), kind: PublicFolderKind::Calendar });
    }
    // (The session's mailbox stands with one calendar of its own.)
    for n in 0..max - 3 {
        out.calendars.push(Calendar { id: 1000 + n as u64, name: format!("Own {n}"), ..Default::default() });
    }
    // (Three calendars the sync removed since the snapshot, each the only row under its number:
    // the safe places a replacement may ask.)
    for (n, id) in [701u64, 702, 703].into_iter().enumerate() {
        out.calendars.push(Calendar {
            id,
            name: format!("Removed {n}"),
            origin: Origin { account, id: format!("sec-{n}"), ..Default::default() },
            ..Default::default()
        });
    }
    out.calendars.push(Calendar { id: 800, name: "Local".into(), ..Default::default() });
    // (Two rows past the cap: one eviction leaves the table full, two too, and only the third
    // opens a place.)
    assert_eq!(out.calendars.len(), max + 2);
    let mut now = out.clone();
    now.account_mut(account).unwrap().opened_public.clear();
    now.calendars.retain(|c| ![701, 702, 703].contains(&c.id));
    now.calendars.push(Calendar {
        id: 601,
        name: "Merged".into(),
        origin: Origin { account, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    super::run_public_stay(&mut out, &now, &Touched::default());
    assert!(out.calendars.iter().any(|c| c.id == 601), "the replacement stands once its places are secured");
    for id in [701u64, 702, 703] {
        assert!(out.calendars.iter().all(|c| c.id != id), "every safe place the replacement needed is taken: {id} is gone");
    }
    assert!(out.calendars.iter().any(|c| c.id == 800), "a row the sync never removed keeps its place");
    assert_eq!(out.calendars.len(), max, "exactly the needed evictions, and the replacement: {}/{}", out.calendars.len(), max);
}

/// An ambiguous split can leave an ordinary calendar and another account's public mirror under
/// one number. The appointment of the ordinary account is judged by its own account's row: the
/// mirror's read-only rights must not refuse its edits (#1270 review round 40).
#[test]
fn an_appointment_of_the_ordinary_account_is_not_judged_by_a_mirror_under_its_number() {
    use mailcraft_model::{Event, PUBLIC_GROUP};
    let (mut s, account) = session();
    let other = s
        .run(
            "account.add",
            &json!({"email": "bob@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let shared: u64 = 46;
    // (The other account's read-only mirror stands first under the number.)
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: other, id: "pf-holidays".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    let e = Event {
        id: 890,
        calendar: shared,
        title: "Mine".into(),
        origin: Origin { account, id: "e-1".into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.events.insert(890, std::sync::Arc::new(e.clone()));
    assert!(crate::cmd::remote::writable_of(&s.mailbox, shared, 0).is_err(), "the first row of the number is the read-only mirror");
    assert!(crate::cmd::remote::writable_of(&s.mailbox, shared, account).is_ok(), "the appointment's own account's row lets the change");
    assert!(crate::cmd::remote::writable_of(&s.mailbox, shared, other).is_err(), "the mirror's own account is still judged by the mirror");
    assert!(crate::cmd::calendar::may_alter(&s, &e).is_ok(), "a command asking of the appointment reaches its own row");
}

/// A repair can leave an ordinary calendar and a read-only mirror under one number. An
/// appointment of the ordinary calendar's account forwards on: the guard asks the account the
/// appointment names, not the number alone; an appointment on a number only the mirror stands
/// under is still refused (#1270 review round 40).
#[test]
fn forwarding_judges_an_appointment_under_a_shared_number_by_its_own_account() {
    use mailcraft_model::{Event, PUBLIC_GROUP};
    let (mut s, account) = session();
    let other = s
        .run(
            "account.add",
            &json!({"email": "bob@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let shared: u64 = 46;
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Team / Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: other, id: "pf-holidays".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: shared,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    let only: u64 = 47;
    s.mailbox.calendars.push(Calendar {
        id: only,
        name: "Team / Birthdays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: other, id: "pf-birth".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    s.mailbox.events.insert(
        891,
        std::sync::Arc::new(Event {
            id: 891,
            calendar: shared,
            title: "Mine".into(),
            origin: Origin { account, id: "e-2".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.mailbox.events.insert(
        892,
        std::sync::Arc::new(Event {
            id: 892,
            calendar: only,
            title: "Theirs".into(),
            origin: Origin { account: other, id: "e-3".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    let forwarded = s.run("calendar.forward", &json!({"id": 891, "to": ["bo@example.org"], "send": true}));
    assert!(forwarded.is_ok(), "the shared number must not let the mirror refuse the ordinary appointment: {forwarded:?}");
    let refused = s.run("calendar.forward", &json!({"id": 892, "to": ["bo@example.org"], "send": true}));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("public folder")), "a mirror-only number still refuses: {refused:?}");
}

/// The merge can keep an ordinary appointment and the mirror's copy of the same server item
/// under one account and one remote id. Deleting the ordinary copy is not held up by the
/// mirror's read-only copy: the queue-presence check never counts a number only the mirror
/// stands under, and the deletion goes up (#1270 review round 40).
#[test]
fn a_delete_of_the_ordinary_copy_is_not_held_up_by_the_mirror_copy_under_its_number() {
    use mailcraft_model::{Event, PUBLIC_GROUP};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-cal".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 701,
        name: "Work".into(),
        origin: Origin { account, id: "own-work".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    s.mailbox.calendars.push(Calendar {
        id: 702,
        name: "Team / Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        rights: Rights::Read,
        ..Default::default()
    });
    s.mailbox.events.insert(
        910,
        std::sync::Arc::new(Event {
            id: 910,
            calendar: 701,
            title: "Mine".into(),
            origin: Origin { account, id: "E".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.mailbox.events.insert(
        911,
        std::sync::Arc::new(Event {
            id: 911,
            calendar: 702,
            title: "Mine".into(),
            origin: Origin { account, id: "E".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    s.run("calendar.delete", &json!({"id": 910})).unwrap();
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.kind == mailcraft_model::remote::EventChangeKind::Delete && c.remote == "E"),
        "the delete waits: {:?}",
        s.mailbox.event_changes
    );
    let upload = crate::cmd::remote::event_upload(&s, account).unwrap();
    assert!(
        upload.ops.iter().any(|op| op.kind == mailcraft_model::remote::EventChangeKind::Delete && op.remote == "E"),
        "the mirror's read-only copy must not answer for the ordinary delete: {:?}",
        upload.ops
    );
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.kind == mailcraft_model::remote::EventChangeKind::Delete && c.remote == "E"),
        "the mirror's copy doesn't make the delete unfit either: {:?}",
        s.mailbox.event_changes
    );
    // (The upload only selects; the settle pass is where a delete whose item the mailbox still
    // shows as here drops out as still-here. Tidying the queue after the upload must keep this
    // one — the mirror's copy under the same number answers for itself, not for the ordinary
    // appointment standing here (#1270 review round 41).)
    let dropped = crate::cmd::remote::settle_changes(&mut s);
    assert!(
        s.mailbox.event_changes.iter().any(|c| c.kind == mailcraft_model::remote::EventChangeKind::Delete && c.remote == "E"),
        "the settle pass keeps the ordinary delete queued beside the mirror's copy: {:?}",
        s.mailbox.event_changes
    );
    assert!(
        !dropped.iter().any(|d| d.account == account && d.kind == mailcraft_model::remote::EventChangeKind::Delete),
        "and doesn't report it as given up: {dropped:?}"
    );
}

/// Undoing a close brings Bob's card back into the reopened book with the fields his own server
/// was read as since the close — and must bring its version too: pairing those fields with the
/// old change key would have the next write of the card overwrite what it never saw (#1270
/// review round 40).
#[test]
fn undoing_a_close_keeps_the_current_version_of_a_foreign_contact_that_survived_untouched() {
    use mailcraft_model::Contact;
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let book = s
        .mailbox
        .contact_folders
        .iter()
        .find(|f| f.account == account && f.owner == FolderOwner::Public && f.remote == "pf-phones")
        .map(|f| f.id)
        .expect("the book came down");
    let foreign = s.mailbox.add_contact(Contact {
        folder: book,
        origin: Origin { account: other, id: "c-b".into(), change_key: "ck-old".into(), ..Default::default() },
        last: "Adams".into(),
        ..Default::default()
    });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    let main = s.mailbox.ensure_main_contact_folder(other).unwrap();
    // (Between the close and the undo, Bob's own read brought the card in anew: a newer name
    // under a newer key.)
    {
        let c = s.mailbox.contact_mut(foreign).unwrap();
        c.last = "Marsh".into();
        c.origin.change_key = "ck-new".into();
    }
    s.mailbox_changed();
    s.run("edit.undo", &json!({})).unwrap();
    let kept = s.mailbox.contact(foreign).expect("the surviving card comes back with the book");
    assert_eq!(kept.folder, book, "the reopened book holds it again");
    assert_ne!(kept.folder, main);
    assert_eq!(kept.last, "Marsh", "the read-in name stands");
    assert_eq!(kept.origin.change_key, "ck-new", "and the version Bob's server knows, not the close's old key");
    assert!(s.mailbox.contact_changes.iter().all(|c| c.contact != foreign), "nothing waits for Bob's server: {:?}", s.mailbox.contact_changes);
}

/// An appointment the mailbox made itself can sit on a uniquely numbered mirror only through a
/// damaged file — and the server can't bring one back. Closing the pick moves it onto a calendar
/// of the mailbox's own instead of sweeping it away with the cache (#1270 review round 40).
#[test]
fn closing_a_sole_mirror_moves_a_local_appointment_onto_the_mailboxes_own_calendar() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-cal".into(),
        name: "Team days".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    let local = s.mailbox.add_event(Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let kept = s.mailbox.event(local).expect("the appointment the server never named stands");
    assert_ne!(kept.calendar, 46, "it leaves the mirror's number");
    assert_ne!(
        s.mailbox.calendar(kept.calendar).map(|c| c.group.clone()).unwrap_or_default(),
        mailcraft_model::PUBLIC_GROUP,
        "it lands on a calendar of the mailbox's own"
    );
}

/// The same close when the mailbox has no calendar of its own left: the close makes one for the
/// appointment rather than lose it — the pick stays closed only once the appointment has a place
/// (#1270 review round 40).
#[test]
fn closing_the_sole_mirror_makes_a_calendar_for_a_local_appointment_when_none_is_left() {
    use mailcraft_model::Event;
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-cal".into(),
        name: "Team days".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    // (Nothing of the mailbox's own stands beside the mirror.)
    s.mailbox.calendars.retain(|c| c.id == 46);
    assert!(s.mailbox.default_calendar().is_none(), "no calendar of the mailbox's own");
    let local = s.mailbox.add_event(Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let kept = s.mailbox.event(local).expect("the appointment the server never named stands");
    let home = s.mailbox.calendar(kept.calendar).expect("a calendar was made to hold it");
    assert_ne!(kept.calendar, 46);
    assert!(home.origin.account == 0 && home.origin.id.is_empty() && home.group != mailcraft_model::PUBLIC_GROUP, "an ordinary row: {home:?}");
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

/// A Graph run answers the first ask it gets for a server id whatever its group: two rows of one
/// Graph calendar under different labels must join one ask — split by the Exchange mirror rule,
/// the second row's series would never get its named probe (#1270 review round 40).
#[test]
fn a_graph_calendar_splits_into_one_ask_whatever_the_rows_labels() {
    let now = 1_765_000_000;
    let mut s = Session::at(mailcraft_model::Mailbox::with_local_account("", ""), now, 0);
    let account = s.run("account.add", &json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    for (calendar, id, group) in [(431u64, "s-work", "Work"), (432, "s-public", mailcraft_model::PUBLIC_GROUP)] {
        s.mailbox.calendars.push(Calendar {
            id: calendar,
            name: format!("Row {calendar}"),
            group: group.into(),
            origin: Origin { account, id: "dup".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id: id.into(), ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    }
    let asks = s.calendar_asks(account, true, None);
    let dup: Vec<_> = asks.iter().filter(|a| a.calendar == "dup").collect();
    assert_eq!(dup.len(), 1, "one ask for one Graph id, whatever the labels: {asks:?}");
    for id in ["s-work", "s-public"] {
        assert!(dup[0].series.iter().any(|asked| asked == id), "the ask carries {id}: {:?}", dup[0].series);
    }
}

/// The cap falls on the calendars that get an ask, not on the rows: a calendar's second row
/// standing past the cap still brings its series into that calendar's ask — cut with the rows,
/// a recurring master only the later row holds would lose its named probe and stand forever
/// after the server deleted the series (#1270 review round 40).
#[test]
fn a_calendar_row_past_the_ask_cap_still_feeds_its_calendar_ask() {
    let now = 1_765_000_000;
    let (mut s, account) = session();
    s.clock.now = Some(now);
    s.mailbox.calendars.push(Calendar {
        id: 500,
        name: "Dup first".into(),
        origin: Origin { account, id: "dup".into(), ..Default::default() },
        ..Default::default()
    });
    for n in 0..crate::sync_driver::calendar::MAX_ASKED as u64 {
        s.mailbox.calendars.push(Calendar {
            id: 501 + n,
            name: format!("Filler {n}"),
            origin: Origin { account, id: format!("fill-{n}"), ..Default::default() },
            ..Default::default()
        });
    }
    s.mailbox.calendars.push(Calendar {
        id: 600,
        name: "Dup second".into(),
        origin: Origin { account, id: "dup".into(), ..Default::default() },
        ..Default::default()
    });
    let mut add = |calendar: u64, id: &str| {
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id: id.into(), ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    };
    add(500, "s-first");
    add(600, "s-late");
    let asks = s.calendar_asks(account, true, None);
    let dup: Vec<_> = asks.iter().filter(|a| a.calendar == "dup").collect();
    assert_eq!(dup.len(), 1, "{asks:?}");
    assert!(dup[0].series.iter().any(|asked| asked == "s-first"), "the first row's series: {:?}", dup[0].series);
    assert!(dup[0].series.iter().any(|asked| asked == "s-late"), "and the row past the cap feeds the same ask: {:?}", dup[0].series);
}

/// A damaged file can save two picked folders' calendars under one local number, and the repair
/// leaves such a pair when the events tell the rows apart by nothing. Closing one pick takes its
/// row; the other pick's row and what stands under the number stay — the next read of that pick
/// refreshes it (#2754).
#[test]
fn closing_a_pick_leaves_the_calendar_saved_under_its_number() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let mirror = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").unwrap().clone();
    let mut second = mirror.clone();
    second.origin.id = "pf-meetings".into();
    second.name = "Meetings".into();
    s.mailbox.calendars.push(second);
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-meetings".into(),
        name: "Meetings".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox
        .events
        .insert(881, std::sync::Arc::new(mailcraft_model::Event { id: 881, calendar: mirror.id, title: "Shared".into(), ..Default::default() }));
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"})).unwrap();
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "the closed pick's row leaves: {:?}", s.mailbox.calendars);
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-meetings"), "the other pick's row stands: {:?}", s.mailbox.calendars);
    assert!(
        s.mailbox.events.values().any(|e| e.id == 881),
        "what stands under the shared number may be the staying pick's: {:?}",
        s.mailbox.events.keys().collect::<Vec<_>>()
    );
}

/// A hidden row of a server calendar whose other row is shown: the ask that the shown one gets
/// carries the hidden row's series too, and a hidden mirror of the same id stays out of it
/// (#3184 review).
#[test]
fn a_hidden_rows_series_ride_the_ask_of_the_shown_row() {
    let now = 1_765_000_000;
    let (mut s, account) = session();
    s.clock.now = Some(now);
    for (calendar, id, group, visible) in [(401, "s-a", "", true), (402, "s-b", "", false), (403, "s-c", mailcraft_model::PUBLIC_GROUP, false)] {
        s.mailbox.calendars.push(Calendar {
            id: calendar,
            name: format!("Twin {calendar}"),
            group: group.into(),
            visible,
            origin: Origin { account, id: "dup".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox
            .add_event(mailcraft_model::Event {
                calendar,
                origin: Origin { account, id: id.into(), ..Default::default() },
                start: mailcraft_time::DateTime::from_timestamp(now, 0),
                end: mailcraft_time::DateTime::from_timestamp(now + 3_600, 0),
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, count: Some(1), ..Default::default() }),
                ..Default::default()
            })
            .unwrap();
    }
    let asks: Vec<_> = s.calendar_asks(account, false, Some((now - 86_400, now + 86_400))).into_iter().filter(|a| a.calendar == "dup").collect();
    assert_eq!(asks.len(), 1, "{asks:?}");
    let mut series = asks[0].series.clone();
    series.sort();
    assert_eq!(series, ["s-a", "s-b"]);
}

/// A run asked for before the owner closed a folder brings nothing of it back, though the owner
/// picked the same folder again meanwhile, whether the first pick was closed or undone; a run
/// asked for since does (#3184 review).
#[test]
fn a_run_from_before_the_close_brings_nothing_to_the_folder_picked_again() {
    for ends in ["publicFolders.close", "edit.undo", "account.edit"] {
        let (mut s, account) = session();
        s.run("publicFolders.list", &json!({"account": account})).unwrap();
        apply_browse(&mut s, result(account, Some(listing()), false));
        let open = |s: &mut Session| s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
        let asked =
            |s: &Session| crate::cmd::ews_directory::ews_directory_request(s, account, None, None, Part::Whole, false).unwrap().public_selection;
        let shown = |s: &Session| s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == "pf-holidays");
        open(&mut s);
        let before = asked(&s);
        assert_ne!(before, 0, "a request that reads a public folder says under which selection");
        if ends == "account.edit" {
            // (Away to another server, which takes the pick, and back: CodeRabbit on #3243.)
            for host in ["backup", "exchange"] {
                let url = format!("https://{host}.example.org/EWS/Exchange.asmx");
                s.run(ends, &json!({"id": account, "ews": {"url": url}})).unwrap();
            }
            s.run("publicFolders.list", &json!({"account": account})).unwrap();
            apply_browse(&mut s, result(account, Some(listing()), false));
        } else {
            s.run(ends, &json!({"id": "pf-holidays"})).unwrap();
        }
        open(&mut s);
        let late = EwsDirectoryResult { public_selection: before, ..result(account, None, true) };
        let said = crate::cmd::ews_directory::apply_ews_directory(&mut s, &late).unwrap();
        assert!(!shown(&s), "{ends}: the ended selection's calendar stays away");
        assert!(!s.mailbox.events.values().any(|e| e.title == "Summer break"), "{ends}");
        assert_eq!(said["calendarsTaken"], false, "{ends}: and the days don't count as read");
        let new = EwsDirectoryResult { public_selection: asked(&s), ..result(account, None, true) };
        crate::cmd::ews_directory::apply_ews_directory(&mut s, &new).unwrap();
        assert!(shown(&s) && s.mailbox.events.values().any(|e| e.title == "Summer break"), "{ends}");
    }
}

/// An agent's close, or its undo of the opening, that is refused because the owner is changing an
/// appointment of the folder closes nothing: the run on its way still brings the folder's
/// calendar (#3184 review).
#[test]
fn a_refused_close_leaves_the_run_on_its_way_its_calendar() {
    for ends in ["publicFolders.close", "edit.undo"] {
        let (mut s, account) = session();
        s.run("publicFolders.list", &json!({"account": account})).unwrap();
        apply_browse(&mut s, result(account, Some(listing()), false));
        s.run("publicFolders.open", &json!({"account": account, "id": "pf-holidays"})).unwrap();
        let asked = crate::cmd::ews_directory::ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().public_selection;
        let run = EwsDirectoryResult { public_selection: asked, ..result(account, None, true) };
        crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
        let event = s.mailbox.events.values().find(|e| e.title == "Summer break").unwrap().id;
        s.owner_changing = vec![event];
        s.agent = Some(crate::agent::Class::ALL.to_vec());
        let refused = s.run(ends, &json!({"id": "pf-holidays"}));
        s.agent = None;
        s.owner_changing = Vec::new();
        assert!(refused.unwrap_err().to_string().contains("the owner is changing in the window"), "{ends}");
        assert!(s.mailbox.event(event).is_some(), "{ends}");
        let said = crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
        assert_eq!(said["calendarsTaken"], true, "{ends}: the folder was never closed");
    }
}

/// A picked public calendar that couldn't be read keeps nothing of the account's own back: one
/// of its calendars that the server no longer lists goes, while the days don't count as read
/// (#3184 review).
#[test]
fn a_public_calendar_left_unread_does_not_keep_a_deleted_own_calendar() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let origin = Origin { account, id: "own-old".into(), ..Default::default() };
    s.mailbox.calendars.push(Calendar { id: 801, name: "Old".into(), origin, rights: Rights::Edit, ..Default::default() });
    let mut run = EwsDirectoryResult { public_unread: true, errors: vec!["not read".into()], ..result(account, None, true) };
    run.events.clear();
    let said = crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.id == "own-old"), "the server doesn't list it any more");
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "the pick's calendar stays");
    assert!(s.mailbox.events.values().any(|e| e.title == "Summer break"), "with what was read of it before");
    assert_eq!(said["calendarsTaken"], false, "and it is asked for again");
}

/// The account's own calendars are kept as read up to where they are though a picked public one
/// can't be read, or isn't taken in: else one no longer shared would have them all read whole at
/// every run. A problem of the account's own keeps nothing (#3184 with #3027).
#[test]
fn a_public_calendar_left_unread_does_not_have_the_own_ones_read_again() {
    let state = || mailcraft_model::sync::EwsCalendarState { calendar: String::new(), state: "S1".into(), from: 1, to: 2_000_000_000 };
    let own = |account| EventsDownload {
        account,
        email: "ada@example.org".into(),
        group: "My Calendars".into(),
        from: 1,
        to: 2_000_000_000,
        complete: true,
        ..Default::default()
    };
    for (case, kept) in [("unread", 1), ("no row", 1), ("own", 0)] {
        let (mut s, account) = session();
        s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
            id: "pf-holidays".into(),
            name: "Team / Holidays".into(),
            kind: PublicFolderKind::Calendar,
        });
        let mut run = EwsDirectoryResult { calendar_states: vec![state()], own_whole: case != "own", ..result(account, None, true) };
        match case {
            // (Its events come without the calendar itself.)
            "no row" => run.calendars.as_mut().unwrap().calendars.retain(|c| c.id != "pf-holidays"),
            _ => {
                run.events.clear();
                run.errors.push("not read".into());
            }
        }
        run.events.push(own(account));
        crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
        let next = crate::cmd::ews_directory::ews_directory_request(&s, account, Some(1), Some(2_000_000_000), Part::Whole, false).unwrap();
        assert_eq!(next.calendar_states.len(), kept, "{case}");
    }
}

/// A public calendar is read at every run: one that brought what is here already leaves nothing
/// to save (#3184 with #3027).
#[test]
fn a_public_calendar_read_again_as_it_was_leaves_nothing_to_save() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let mut run = result(account, None, true);
    run.contacts.clear();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    assert!(s.dirty, "the first read brought it");
    s.dirty = false;
    let before = s.mailbox.clone();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    assert!(s.mailbox == before && !s.dirty, "the second changed nothing");
    run.events[0].events[0].title = "Winter break".into();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    assert!(s.dirty && s.mailbox.events.values().any(|e| e.title == "Winter break"), "a change is saved");
}

/// So with a public address book, read at every run too: only what it changed is saved, and a step
/// of its confirmation cursor (#3243 with #3027).
#[test]
fn a_public_address_book_read_again_as_it_was_leaves_nothing_to_save() {
    let (mut s, account) = session();
    keep_book_pick(&mut s, account, "pf-phones");
    let mut run = result(account, None, false);
    run.contacts = vec![ContactsDownload {
        account,
        email: "ada@example.org".into(),
        complete: true,
        contacts: vec![mailcraft_model::remote::RemoteContact { id: "c-1".into(), display_name: "Kit Lee".into(), ..Default::default() }],
        folder: Some(RemoteContactFolder { id: "pf-phones".into(), name: "Phone list".into(), owner: FolderOwner::Public, ..Default::default() }),
        ..Default::default()
    }];
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    assert!(s.dirty && s.mailbox.contacts.len() == 1, "the first read brought it");
    let saves = |s: &mut Session, run: &EwsDirectoryResult| {
        s.dirty = false;
        crate::cmd::ews_directory::apply_ews_directory(s, run).unwrap();
        s.dirty
    };
    assert!(!saves(&mut s, &run), "the second changed nothing");
    run.contacts[0].confirm_walked = 2;
    assert!(saves(&mut s, &run), "where the next refresh goes on asking is saved");
    run.contacts[0].contacts[0].display_name = "Kit Lee-Hart".into();
    assert!(saves(&mut s, &run), "and so is a change");
}

/// An own appointment that waits to be deleted says nothing of the public folder's copy of the
/// same server name: a read of the public calendar brings that copy (#3184 review).
#[test]
fn an_own_deletion_on_its_way_does_not_keep_a_public_copy_out() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: PublicFolderKind::Calendar,
    });
    let origin = Origin { account, id: "own-work".into(), ..Default::default() };
    s.mailbox.calendars.push(Calendar { id: 801, name: "Work".into(), origin, rights: Rights::Edit, ..Default::default() });
    let origin = Origin { account, id: "ev-1".into(), ..Default::default() };
    let own = s.mailbox.add_event(mailcraft_model::Event { calendar: 801, title: "Mine".into(), origin, ..Default::default() }).unwrap();
    s.run("calendar.delete", &json!({"id": own})).unwrap();
    let mut run = result(account, None, true);
    run.calendars.as_mut().unwrap().calendars.push(RemoteCalendar { id: "own-work".into(), name: "Work".into(), ..Default::default() });
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &run).unwrap();
    let mirror = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-holidays").unwrap().id;
    let copies: Vec<_> = s.mailbox.events.values().filter(|e| e.origin.id == "ev-1").map(|e| e.calendar).collect();
    assert_eq!(copies, [mirror], "the public copy came, the deleted appointment didn't");
    assert!(s.mailbox.event_changes.iter().any(|c| c.kind == mailcraft_model::remote::EventChangeKind::Delete), "and the deletion still waits");
}

/// An appointment that waited to go up can sit on a mirror of its account through a damaged
/// file: the server never had it, so closing the folder keeps it, on this computer (#3184
/// review).
#[test]
fn closing_a_mirror_keeps_an_appointment_that_waited_to_go_up() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
        id: "pf-cal".into(),
        name: "Team days".into(),
        kind: PublicFolderKind::Calendar,
    });
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    let mut add = |title: &str, id: &str| {
        let origin = Origin { account, id: id.into(), ..Default::default() };
        s.mailbox.add_event(mailcraft_model::Event { calendar: 46, title: title.into(), origin, ..Default::default() }).unwrap()
    };
    let (unsent, copy) = (add("Dentist", ""), add("Fair", "pf-ev"));
    s.mailbox.event_changes.push(EventChange { account, kind: EventChangeKind::Create, event: unsent, token: "t".into(), ..Default::default() });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let kept = s.mailbox.event(unsent).expect("the appointment the server never had stands");
    assert!(kept.origin.is_local(), "on this computer: {:?}", kept.origin);
    assert!(s.mailbox.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "in a calendar no server keeps");
    assert!(s.mailbox.event(copy).is_none(), "the folder's own copy goes");
    assert!(s.mailbox.event_changes.is_empty(), "and nothing waits for a calendar that is gone: {:?}", s.mailbox.event_changes);
}

/// A folder closed while its run was on its way is left out of what the run brought, and says
/// nothing of the account's own calendars: one the server no longer lists goes, one under the
/// closed folder's own id stays, as the descriptor left out was the only word about it (#3184
/// review).
#[test]
fn a_folder_closed_meanwhile_does_not_keep_a_deleted_own_calendar() {
    for (id, goes) in [("own-old", true), ("pf-holidays", false)] {
        let (mut s, account) = session();
        let origin = Origin { account, id: id.into(), ..Default::default() };
        s.mailbox.calendars.push(Calendar { id: 801, name: "Old".into(), origin, rights: Rights::Edit, ..Default::default() });
        let said = crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
        assert_eq!(!s.mailbox.calendars.iter().any(|c| c.id == 801), goes, "{id}");
        assert!(!s.mailbox.calendars.iter().any(|c| c.group == mailcraft_model::PUBLIC_GROUP), "{id}: the closed folder stays away");
        assert_eq!(said["calendarsTaken"], false, "{id}: the read was of another selection");
    }
}

/// Another account's appointment that waited to go up, on a closing folder's calendar, is kept on
/// this computer too: no server has it (CodeRabbit on #3243).
#[test]
fn closing_a_mirror_keeps_another_accounts_unsent_appointment() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    let other = json!({"email": "ben@example.net", "kind": "exchange", "ews": {"url": "https://exchange.example.net/EWS/Exchange.asmx"}});
    let other = s.run("account.add", &other).unwrap()["id"].as_u64().unwrap();
    let folder = PublicFolder { id: "pf-cal".into(), name: "Team days".into(), kind: PublicFolderKind::Calendar };
    s.mailbox.account_mut(account).unwrap().opened_public.push(folder);
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    let origin = Origin { account: other, ..Default::default() };
    let unsent = s.mailbox.add_event(mailcraft_model::Event { calendar: 46, title: "Dentist".into(), origin, ..Default::default() }).unwrap();
    s.mailbox.event_changes.push(EventChange {
        account: other,
        kind: EventChangeKind::Create,
        event: unsent,
        token: "t".into(),
        ..Default::default()
    });
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let kept = s.mailbox.event(unsent).expect("the appointment no server has stands");
    assert!(s.mailbox.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "in a calendar no server keeps");
    assert!(s.mailbox.event_changes.is_empty(), "and nothing waits for a calendar that is gone: {:?}", s.mailbox.event_changes);
}

/// Nor does it go into one whose number a copy of a calendar on the web, or another server's
/// calendar, has too: it would go when that is next read. The closing one makes the room when there
/// are as many calendars as there may be (CodeRabbit on #3184).
#[test]
fn an_appointment_kept_from_a_closing_folder_keeps_off_any_shared_number() {
    for (web, full) in [(true, false), (false, false), (true, true), (false, true)] {
        let (mut s, account) = session();
        let folder = PublicFolder { id: "pf-a".into(), name: "Team".into(), kind: PublicFolderKind::Calendar };
        s.mailbox.account_mut(account).unwrap().opened_public.push(folder);
        let origin = |id: &str| Origin { account, id: id.into(), ..Default::default() };
        let other = match web {
            true => Calendar { id: 47, subscription: Some(Default::default()), ..Default::default() },
            false => Calendar { id: 47, origin: origin("own-work"), ..Default::default() },
        };
        let mirror =
            Calendar { id: 46, group: mailcraft_model::PUBLIC_GROUP.into(), rights: Rights::Read, origin: origin("pf-a"), ..Default::default() };
        s.mailbox.calendars = vec![Calendar { id: 47, name: "Mine".into(), ..Default::default() }, other, mirror];
        if full {
            let more = (3..crate::cmd::remote::MAX_CALENDARS).map(|n| Calendar {
                id: 1_000 + n as u64,
                origin: origin(&format!("own-{n}")),
                ..Default::default()
            });
            s.mailbox.calendars.extend(more);
        }
        let kept = s.mailbox.add_event(mailcraft_model::Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
        s.run("publicFolders.close", &json!({"account": account, "id": "pf-a"})).unwrap();
        let kept = s.mailbox.event(kept).expect("the appointment stands").calendar;
        assert_ne!(kept, 47, "web: {web}, full: {full}");
        assert!(s.mailbox.calendar(kept).is_some_and(|c| c.origin.is_local() && !c.is_subscribed()), "web: {web}, full: {full}");
        assert!(s.mailbox.calendars.len() <= crate::cmd::remote::MAX_CALENDARS);
    }
}

/// A calendar the server no longer lists, whose number only another account's public folder still
/// has: what was changed there and not sent is kept on this computer, the server's other copies go,
/// and the public folder's own stay (CodeRabbit on #3243).
#[test]
fn a_gone_calendars_unsent_edit_is_kept_beside_another_accounts_mirror() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    let other = json!({"email": "ben@example.net", "kind": "exchange", "ews": {"url": "https://exchange.example.net/EWS/Exchange.asmx"}});
    let other = s.run("account.add", &other).unwrap()["id"].as_u64().unwrap();
    let folder = PublicFolder { id: "pf-h".into(), name: "Team".into(), kind: PublicFolderKind::Calendar };
    s.mailbox.account_mut(other).unwrap().opened_public.push(folder);
    for (owner, id, group) in [(other, "pf-h", mailcraft_model::PUBLIC_GROUP), (account, "own-gone", "")] {
        let origin = Origin { account: owner, id: id.into(), ..Default::default() };
        s.mailbox.calendars.push(Calendar { id: 40, name: id.into(), group: group.into(), origin, ..Default::default() });
    }
    let event = |owner: u64, id: &str| Event {
        calendar: 40,
        title: id.into(),
        origin: Origin { account: owner, id: id.into(), ..Default::default() },
        ..Default::default()
    };
    let [edited, made, copy, theirs] = [event(account, "ev-edited"), event(account, ""), event(account, "ev-copy"), event(other, "pf-ev")]
        .map(|event| s.mailbox.add_event(event).unwrap());
    s.mailbox.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Update,
        event: edited,
        remote: "ev-edited".into(),
        base: Some(Box::new(Event { title: "As the server has it".into(), ..event(account, "ev-edited") })),
        ..Default::default()
    });
    let main = RemoteCalendar { id: "own-main".into(), name: String::new(), main: true, ..Default::default() };
    crate::cmd::remote::apply_calendars(&mut s, &CalendarsDownload { account, complete: true, calendars: vec![main], ..Default::default() }).unwrap();
    for unsent in [edited, made] {
        let kept = s.mailbox.event(unsent).expect("what no server has stands");
        assert!(s.mailbox.calendar(kept.calendar).is_some_and(|c| c.id != 40 && c.origin.is_local()), "on this computer");
    }
    assert!(s.mailbox.event_changes.is_empty(), "{:?}", s.mailbox.event_changes);
    assert!(s.mailbox.event(copy).is_none(), "the gone calendar's copy goes");
    assert_eq!(s.mailbox.event(theirs).map(|e| e.calendar), Some(40), "the public folder's stays");
}

/// An appointment kept from a closing folder doesn't go into a calendar whose number another
/// public folder's calendar has too, as a damaged file can have it: it would be held for that
/// folder's and only be read (#3184 review).
#[test]
fn an_appointment_kept_from_a_closing_folder_keeps_off_another_folders_number() {
    let (mut s, account) = session();
    s.mailbox.calendars.clear();
    s.mailbox.calendars.push(Calendar { id: 47, name: "Mine".into(), ..Default::default() });
    for (id, pick) in [(46, "pf-a"), (47, "pf-b")] {
        let folder = PublicFolder { id: pick.into(), name: pick.into(), kind: PublicFolderKind::Calendar };
        s.mailbox.account_mut(account).unwrap().opened_public.push(folder);
        s.mailbox.calendars.push(Calendar {
            id,
            name: pick.into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account, id: pick.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let kept = s.mailbox.add_event(mailcraft_model::Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-a"})).unwrap();
    let kept = s.mailbox.event(kept).expect("the appointment stands");
    assert!(s.mailbox.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()));
    assert!(!super::holds_on_mirror(&s.mailbox, kept), "in calendar {}", kept.calendar);
}

/// Undoing the opening of a book leaves nothing of it standing, though it holds a contact of an
/// account that can take none in: the owner's own close is refused there, but an undo asks nobody,
/// so that contact stays on this computer, and so does one made here (#1263).
#[test]
fn an_undone_open_leaves_no_book_behind_when_a_contact_in_it_has_nowhere_to_go() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::{ContactFolder, MAX_CONTACT_FOLDERS};
    let (mut s, account) = session();
    let mut twin = s.mailbox.account(account).unwrap().clone();
    twin.email = "bob@example.org".into();
    let other = s.mailbox.add_account(twin);
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let book = s.mailbox.contact_folder_named(account, &FolderOwner::Public, "pf-phones").unwrap();
    for n in 0..MAX_CONTACT_FOLDERS {
        s.mailbox.contact_folders.push(ContactFolder { id: 20_000 + n as u64, account: other, remote: format!("books/{n}"), ..Default::default() });
    }
    let held = |origin: Origin| Contact { folder: book, origin, ..Default::default() };
    let foreign = s.mailbox.add_contact(held(Origin { account: other, id: "c-b".into(), ..Default::default() }));
    let made = s.mailbox.add_contact(held(Origin { account, ..Default::default() }));
    assert!(s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).is_err(), "the owner's close waits");
    let before = s.mailbox.clone();
    let owner = s.mailbox.account_mut(account).unwrap();
    owner.opened_public.clear();
    crate::cmd::public_folders::after_open_swap(&mut s.mailbox, &before, account);
    assert!(s.mailbox.contact_folder(book).is_none(), "the book is gone");
    assert!(s.mailbox.contacts.values().all(|c| c.folder != book && c.origin.id != "c-1"), "and what was read of it");
    for id in [foreign, made] {
        assert_eq!(s.mailbox.contact(id).map(|c| (c.folder, c.origin.account)), Some((0, 0)));
    }
}

/// The address-book half of #2754: a file can save two picked books under one local number. Closing
/// one takes its row, and leaves the other pick's row and the contacts that may be its own; and
/// where the load kept only one of the two rows, closing either leaves the other picked, for the
/// next read to bring it whole.
#[test]
fn closing_a_book_leaves_the_book_saved_under_its_number() {
    let shared = || {
        let (mut s, account) = session();
        s.run("publicFolders.list", &json!({"account": account})).unwrap();
        apply_browse(&mut s, result(account, Some(listing()), false));
        s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
        crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
        let mut second = s.mailbox.contact_folders.iter().find(|f| f.remote == "pf-phones").unwrap().clone();
        let number = second.id;
        (second.remote, second.name) = ("pf-suppliers".into(), "Suppliers".into());
        s.mailbox.contact_folders.push(second);
        s.mailbox.account_mut(account).unwrap().opened_public.push(PublicFolder {
            id: "pf-suppliers".into(),
            name: "Suppliers".into(),
            kind: PublicFolderKind::Contacts,
        });
        s.mailbox.add_contact(mailcraft_model::Contact {
            folder: number,
            origin: Origin { account, id: "c-2".into(), ..Default::default() },
            ..Default::default()
        });
        (s, account)
    };
    let row = |s: &Session, account: u64, id: &str| s.mailbox.contact_folder_named(account, &FolderOwner::Public, id);
    let (mut s, account) = shared();
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-phones"})).unwrap();
    assert!(row(&s, account, "pf-phones").is_none() && row(&s, account, "pf-suppliers").is_some(), "only the closed pick's row leaves");
    assert!(s.mailbox.contacts.values().any(|c| c.origin.id == "c-2"), "what stands under the number may be the staying pick's");
    for (closed, stays) in [("pf-phones", "pf-suppliers"), ("pf-suppliers", "pf-phones")] {
        let (mut s, account) = shared();
        s.mailbox.repair();
        s.run("publicFolders.close", &json!({"account": account, "id": closed})).unwrap();
        assert!(row(&s, account, closed).is_none() && pick_shown(&s, account, stays), "{closed} is closed, {stays} stays picked");
        let mut next = result(account, None, true);
        let book = next.contacts.last_mut().unwrap();
        book.folder.as_mut().unwrap().id = stays.into();
        book.contacts[0].id = "c-2".into();
        next.public_selection = s.public_closes.number();
        crate::cmd::ews_directory::apply_ews_directory(&mut s, &next).unwrap();
        let held: Vec<&str> =
            s.mailbox.contacts.values().filter(|c| Some(c.folder) == row(&s, account, stays)).map(|c| c.origin.id.as_str()).collect();
        assert_eq!(held, ["c-2"], "the next read has {stays} whole");
    }
}

/// A swap of mailboxes that leaves a public book's row behind takes what was read of the book with
/// it, and never a contact that was made here: no server has one to bring back (#1263).
#[test]
fn a_swap_past_a_public_book_keeps_a_contact_made_here() {
    use mailcraft_model::Contact;
    use mailcraft_model::contact_sync::ContactFolder;
    let (mut s, account) = session();
    let held = |id: &str| Contact { folder: 60, origin: Origin { account, id: id.into(), ..Default::default() }, ..Default::default() };
    let read = s.mailbox.add_contact(held("c-1"));
    let made = s.mailbox.add_contact(held(""));
    let gone = s.mailbox.clone();
    s.mailbox.contact_folders.push(ContactFolder { id: 60, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let with_book = s.mailbox.clone();
    let here = |mb: &mailcraft_model::Mailbox, id: u64| mb.contact(id).map(|c| (c.folder, c.origin.account));
    // (The book's row went with the swap, its contacts didn't.)
    let mut swapped = gone.clone();
    crate::cmd::public_folders::after_open_swap(&mut swapped, &with_book, account);
    assert_eq!((here(&swapped, read), here(&swapped, made)), (None, Some((0, 0))));
    // (The step's mailbox has the book, the present one doesn't, and keeps the contact here.)
    let mut now = gone;
    let kept = now.contact_mut(made).unwrap();
    (kept.folder, kept.origin) = (0, Origin::default());
    let _ = now.remove_contact(read);
    let mut undone = with_book;
    crate::cmd::contacts_remote::after_undo(&mut undone, &now, &Default::default());
    assert_eq!((here(&undone, read), here(&undone, made)), (None, Some((0, 0))));
}

/// The preview of an undone open says of each contact in the book what the undo then does: the
/// folder's own goes, one made here, one of another account and one that may be in a book that
/// stays stand (CodeRabbit on #3243).
#[test]
fn the_undo_preview_keeps_the_contacts_an_undone_open_keeps() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    let ben = json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}});
    let ben = s.run("account.add", &ben).unwrap()["id"].as_u64().unwrap();
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let theirs = s.mailbox.contacts.values().find(|c| c.origin.account == account && c.origin.id == "c-1").unwrap().clone();
    let mut add = |account: u64, id: &str| {
        let origin = Origin { account, id: id.into(), ..Default::default() };
        s.mailbox.add_contact(mailcraft_model::Contact { folder: theirs.folder, display_name: "Grace".into(), origin, ..Default::default() })
    };
    let contacts = [(theirs.id, true), (add(0, ""), false), (add(account, ""), false), (add(ben, "ben-c"), false), (add(0, "c-9"), true)];
    for shared in [false, true] {
        if shared {
            // (A damaged file can have a book of the other account's under the same number.)
            let twin = mailcraft_model::contact_sync::ContactFolder { id: theirs.folder, account: ben, name: "Bens".into(), ..Default::default() };
            s.mailbox.contact_folders.push(twin);
        }
        let (_, taken) = s.undo_takes(false);
        for (contact, goes) in contacts {
            let goes = goes && !(shared && contact == contacts[4].0);
            assert_eq!(taken.contains(&format!("contact {contact}")), goes, "the undo, contact {contact}, shared: {shared}");
            assert_eq!(s.undo_removes(false, contact), goes, "the preview, contact {contact}, shared: {shared}");
        }
    }
    s.run("edit.undo", &json!({})).unwrap();
    for (contact, goes) in contacts {
        let goes = goes && contact != contacts[4].0;
        assert_eq!(s.mailbox.contact(contact).is_none(), goes, "what the undo did, contact {contact}");
    }
}

/// An undo that puts an appointment made here back on a mirror, and then has no room for the
/// mirror, keeps the appointment in a calendar of the mailbox's own; with no such calendar and no
/// room for one, the mirror stays (CodeRabbit on #3243). So it does when the only such calendar has
/// a subscription's number, and another undo leaves the appointment there; another account's
/// waiting deletion stays in any case (CodeRabbit on #3184).
#[test]
fn the_trim_keeps_an_appointment_made_here() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    for (own, subscribed) in [(true, 6_000), (false, 6_000), (false, 900)] {
        let (mut s, account) = session();
        s.mailbox.account_mut(account).unwrap().opened_public = listing();
        let ews = json!({"url": "https://exchange.example.org/EWS/Exchange.asmx"});
        let other = s.run("account.add", &json!({"email": "bo@example.org", "kind": "exchange", "ews": ews})).unwrap()["id"].as_u64().unwrap();
        let mut then = s.mailbox.clone();
        then.calendars.clear();
        if own || subscribed == 900 {
            then.calendars.push(Calendar { id: 900, name: "Mine".into(), ..Default::default() });
        }
        then.calendars.push(Calendar {
            id: 5_010,
            group: mailcraft_model::PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
            ..Default::default()
        });
        then.calendars.push(Calendar { id: 4_000, origin: Origin { account, id: "own-other".into(), ..Default::default() }, ..Default::default() });
        let origin = Origin { account, id: "pf-ev".into(), ..Default::default() };
        let mine = then.add_event(Event { calendar: 5_010, title: "Dentist".into(), ..Default::default() }).unwrap();
        let theirs = then.add_event(Event { calendar: 5_010, title: "Fair".into(), origin, ..Default::default() }).unwrap();
        // (Another account's, which that one's server has: it stays that account's.)
        let origin = Origin { account: other, id: "ev-bo".into(), ..Default::default() };
        let bos = then.add_event(Event { calendar: 5_010, title: "Review".into(), origin, ..Default::default() }).unwrap();
        while then.calendars.len() < crate::cmd::remote::MAX_CALENDARS {
            let id = 10_000 + then.calendars.len() as u64;
            then.calendars.push(Calendar { id, origin: Origin { account, id: format!("fill-{id}"), ..Default::default() }, ..Default::default() });
        }
        let gone =
            Event { id: 998, calendar: 5_010, origin: Origin { account: other, id: "ev-gone".into(), ..Default::default() }, ..Default::default() };
        let base = Some(Box::new(gone));
        then.event_changes.push(EventChange { account: other, kind: EventChangeKind::Delete, event: 998, base, ..Default::default() });
        let mut now = then.clone();
        now.calendars.retain(|c| c.origin.id != "own-other");
        now.calendars.push(Calendar {
            id: subscribed,
            subscription: Some(mailcraft_model::subscription::Subscription { host: "cal.example.org".into(), ..Default::default() }),
            ..Default::default()
        });
        let touched = crate::undo::Touched::with_calendars(&[(account, "own-other")]);
        let (back, _) = crate::undo::keep_in_step(then, &touched, &now, mailcraft_i18n::Lang::English);
        let kept = back.event(mine).expect("the appointment made here stands");
        assert_eq!(kept.calendar, if own { 900 } else { 5_010 }, "own: {own}");
        assert_eq!(back.calendars.iter().any(|c| c.id == 5_010), !own, "own: {own}");
        assert_eq!(back.event(theirs).is_some(), !own, "the folder's own copy goes with the mirror, own: {own}");
        let kept = back.event(bos).expect("another account's appointment stands");
        assert_eq!((kept.calendar, kept.origin.account), (if own { 900 } else { 5_010 }, other), "own: {own}");
        assert_eq!(back.event_changes.iter().map(|c| c.event).collect::<Vec<_>>(), [998], "own: {own}");
        let (again, _) = crate::undo::keep_in_step(back.clone(), &crate::undo::Touched::default(), &back, mailcraft_i18n::Lang::English);
        assert!(again.event(mine).is_some(), "after another undo, own: {own}, subscribed: {subscribed}");
        if !own {
            // (Nor does closing it: there is still no place for the appointment.)
            s.mailbox = again;
            let refused = s.run("publicFolders.close", &json!({"account": account, "id": "pf-holidays"}));
            assert!(refused.is_err(), "subscribed: {subscribed}");
            assert_eq!(s.mailbox.event(mine).map(|e| e.calendar), Some(5_010), "subscribed: {subscribed}");
        }
    }
}

/// A number the mirror of one account shares with ordinary calendars of another: the mirror's copy
/// still doesn't answer for the first account's deletion, while a copy on an ordinary calendar of
/// that account, or on one of the mailbox's own, under the number does (CodeRabbit on #3243).
#[test]
fn a_mirrors_copy_answers_for_no_deletion_under_a_number_shared_with_another_account() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    use mailcraft_model::{Event, PUBLIC_GROUP};
    for (ordinary, stays) in [("another account's", true), ("the account's", false), ("the mailbox's", false)] {
        let (mut s, account) = session();
        let ews = json!({"url": "https://exchange.example.org/EWS/Exchange.asmx"});
        let other = s.run("account.add", &json!({"email": "bo@example.org", "kind": "exchange", "ews": ews})).unwrap()["id"].as_u64().unwrap();
        s.mailbox.account_mut(account).unwrap().opened_public = listing();
        let row = |origin: Origin, group: &str| Calendar { id: 702, group: group.into(), origin, ..Default::default() };
        let named = |account: u64, id: &str| Origin { account, id: id.into(), ..Default::default() };
        s.mailbox.calendars.push(row(named(account, "pf-holidays"), PUBLIC_GROUP));
        match ordinary {
            "another account's" => s.mailbox.calendars.extend([row(named(other, "one"), ""), row(named(other, "two"), "")]),
            "the account's" => s.mailbox.calendars.push(row(named(account, "own"), "")),
            _ => s.mailbox.calendars.push(row(Origin::default(), "")),
        }
        let copy = Event { id: 911, calendar: 702, title: "Mine".into(), origin: named(account, "E"), ..Default::default() };
        s.mailbox.events.insert(911, std::sync::Arc::new(copy.clone()));
        let base = Some(Box::new(Event { id: 910, calendar: 701, ..copy }));
        s.mailbox.event_changes.push(EventChange {
            account,
            kind: EventChangeKind::Delete,
            event: 910,
            remote: "E".into(),
            base,
            ..Default::default()
        });
        crate::cmd::remote::settle_changes(&mut s);
        assert_eq!(!s.mailbox.event_changes.is_empty(), stays, "{ordinary} calendar under the number");
    }
}

/// Add to Contacts makes the owner a contact of their own of a sender who is in a public address
/// book, whose entry can't be edited; from then on theirs is the one shown (malard on #3243).
#[test]
fn a_sender_in_a_public_book_can_be_added_to_the_owners_contacts() {
    let (mut s, account) = session();
    s.run("publicFolders.list", &json!({"account": account})).unwrap();
    apply_browse(&mut s, result(account, Some(listing()), false));
    s.run("publicFolders.open", &json!({"account": account, "id": "pf-phones"})).unwrap();
    crate::cmd::ews_directory::apply_ews_directory(&mut s, &result(account, None, true)).unwrap();
    let public = s.mailbox.contacts.values().find(|c| c.origin.id == "c-1").unwrap().id;
    s.mailbox.contact_mut(public).unwrap().emails = vec![mailcraft_model::Labeled::new("work", "desk@example.org")];
    let folder = s.mailbox.folders.iter().find(|f| f.account == account).unwrap().id;
    let from = mailcraft_model::Address::new("Front Desk", "Desk@example.org");
    let message = s.mailbox.add_message(mailcraft_model::Message { folder, from, ..Default::default() }).unwrap();

    let made = s.run("people.fromMessage", &json!({"id": message})).unwrap();
    assert_eq!(made["existing"], false);
    let own = made["id"].as_u64().unwrap();
    assert_ne!(own, public);
    let contact = s.mailbox.contact(own).unwrap();
    assert!(!crate::cmd::contacts_remote::read_only(&s.mailbox, contact) && contact.last == "Desk");
    assert!(s.mailbox.contact(public).is_some(), "the book keeps its entry");
    assert_eq!(s.run("people.fromMessage", &json!({"id": message})).unwrap(), json!({"id": own, "existing": true}));

    // One in a book of the account's own is theirs, also where it can only be read.
    s.mailbox.remove_contact(own).unwrap();
    let read_only = s.mailbox.contact(public).unwrap().folder;
    s.mailbox.contact_folders.iter_mut().find(|f| f.id == read_only).unwrap().owner = FolderOwner::Own;
    assert!(crate::cmd::contacts_remote::read_only(&s.mailbox, s.mailbox.contact(public).unwrap()));
    assert_eq!(s.run("people.fromMessage", &json!({"id": message})).unwrap(), json!({"id": public, "existing": true}));
}

/// A mailbox whose one public calendar, number 46, is shown for the first of two Exchange server
/// accounts: the session, that account and the other.
fn one_mirror_two_accounts() -> (Session, u64, u64) {
    let (mut s, account) = session();
    let other = json!({"email": "ben@example.net", "kind": "exchange", "ews": {"url": "https://exchange.example.net/EWS/Exchange.asmx"}});
    let other = s.run("account.add", &other).unwrap()["id"].as_u64().unwrap();
    let folder = PublicFolder { id: "pf-cal".into(), name: "Team days".into(), kind: PublicFolderKind::Calendar };
    s.mailbox.account_mut(account).unwrap().opened_public.push(folder);
    s.mailbox.calendars.push(Calendar {
        id: 46,
        name: "Team days".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    (s, account, other)
}

/// Another account's appointment its server has, left on a closing folder's calendar by a damaged
/// file: it and the change that waits for it are that account's still, and the change goes up. One
/// of an account that is gone goes with the folder (CodeRabbit on #3184).
#[test]
fn closing_a_mirror_keeps_another_accounts_edited_appointment() {
    for (beside_a_copy, main_of_other) in [(false, true), (false, false), (true, true)] {
        kept_as_another_accounts(beside_a_copy, main_of_other);
    }
}

/// `beside_a_copy`: a copy of a calendar on the web has the number too. `main_of_other`: the calendar
/// things here can be moved to is that account's, or the closed folder's account's.
fn kept_as_another_accounts(beside_a_copy: bool, main_of_other: bool) {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account, other) = one_mirror_two_accounts();
    let main = Origin { account: if main_of_other { other } else { account }, ..Default::default() };
    s.mailbox.calendars.push(Calendar { id: 47, name: "Calendar".into(), origin: main, rights: Rights::Edit, ..Default::default() });
    let of = |owner: u64, title: &str| Event {
        calendar: 46,
        title: title.into(),
        origin: Origin { account: owner, id: "ev-1".into(), change_key: "CK1".into(), ..Default::default() },
        ..Default::default()
    };
    let edited = s.mailbox.add_event(of(other, "Review, moved")).unwrap();
    let nobodys = s.mailbox.add_event(of(77, "Fair")).unwrap();
    let base = Some(Box::new(Event { id: edited, ..of(other, "Review") }));
    let kind = EventChangeKind::Update;
    s.mailbox.event_changes.push(EventChange { account: other, kind, event: edited, remote: "ev-1".into(), base, ..Default::default() });
    if beside_a_copy {
        s.mailbox.calendars.push(Calendar { id: 46, name: "Web".into(), subscription: Some(Default::default()), ..Default::default() });
    }
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let kept = s.mailbox.event(edited).expect("it is the other account's");
    assert_eq!((kept.origin.account, kept.origin.id.as_str()), (other, "ev-1"));
    let there = s.mailbox.calendar(kept.calendar).unwrap();
    assert!(there.origin.is_local() && !there.is_subscribed(), "in a calendar that is there");
    let up = |s: &Session| {
        let up = crate::cmd::remote::event_upload(s, other).unwrap();
        up.ops.iter().map(|op| (op.kind, op.remote.clone())).collect::<Vec<_>>()
    };
    assert_eq!(up(&s), [(kind, "ev-1".to_owned())], "its edit goes up");
    // (And it isn't moved to an account's calendar: that one's server has it.)
    let said = s.run("calendar.moveToAccount", &json!({})).unwrap();
    assert_eq!((said["moved"].as_u64(), said["already"].as_u64()), (Some(0), Some(0)), "{said}");
    assert!(s.mailbox.event(edited).is_some_and(|e| e.origin.account == other));
    assert_eq!(up(&s), [(kind, "ev-1".to_owned())], "nor does its edit go");
    assert_eq!(s.mailbox.event(nobodys).is_some(), beside_a_copy, "what no account here has goes with the calendar");
}

/// An appointment a server named with no account said, beside a public folder's calendar and one of
/// the mailbox's own under one number: closing the folder leaves it, as it may be either's, and it
/// is not sent up as the owner's afterwards (CodeRabbit on #3184).
#[test]
fn what_may_have_been_a_closed_folders_is_not_moved_to_the_accounts_calendar() {
    use mailcraft_model::Event;
    let (mut s, account, _) = one_mirror_two_accounts();
    s.mailbox.calendars.push(Calendar { id: 46, name: "Mine".into(), ..Default::default() });
    let main = Origin { account, id: String::new(), ..Default::default() };
    s.mailbox.calendars.push(Calendar { id: 47, name: "Calendar".into(), origin: main, rights: Rights::Edit, ..Default::default() });
    let mut add = |title: &str, id: &str| {
        let origin = Origin { id: id.into(), ..Default::default() };
        let (start, end) = (mailcraft_time::DateTime::from_timestamp(1_000, 0), mailcraft_time::DateTime::from_timestamp(4_600, 0));
        s.mailbox.add_event(Event { calendar: 46, title: title.into(), start, end, origin, ..Default::default() }).unwrap()
    };
    let (unsure, mine) = (add("Fair", "pf-ev"), add("Dentist", ""));
    s.run("publicFolders.close", &json!({"account": account, "id": "pf-cal"})).unwrap();
    let said = s.run("calendar.moveToAccount", &json!({})).unwrap();
    assert_eq!((said["moved"].as_u64(), said["kept"][0]["id"].as_u64()), (Some(1), Some(unsure)), "{said}");
    assert_eq!(s.mailbox.event(unsure).map(|e| e.calendar), Some(46));
    assert_eq!(s.mailbox.event_changes.iter().map(|c| c.event).collect::<Vec<_>>(), [mine]);
}

/// An ordinary calendar and a public folder's of one account under one number: what is in it is
/// judged by the ordinary one, whichever comes first. With two ordinary ones it can't be told, and
/// a number only the folder has stays read only (CodeRabbit on #3184).
#[test]
fn an_ordinary_calendar_decides_beside_a_mirror_of_its_own_account_in_either_order() {
    let (mut s, account, _) = one_mirror_two_accounts();
    let writable = |s: &Session| crate::cmd::remote::writable_of(&s.mailbox, 46, account).is_ok();
    assert!(!writable(&s), "the folder's alone");
    let work = |id: &str| Calendar {
        id: 46,
        name: id.into(),
        origin: Origin { account, id: id.into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    };
    s.mailbox.calendars.push(work("own-work"));
    assert!(writable(&s), "the folder's first");
    s.mailbox.calendars.reverse();
    assert!(writable(&s), "the ordinary one first");
    s.mailbox.calendars.push(work("own-other"));
    assert!(!writable(&s), "two ordinary ones");
}

/// A damaged file can leave a public folder's calendar first under the number of a calendar on a
/// calendar server: what waits to go to that server is counted all the same.
#[test]
fn what_waits_for_a_calendar_server_is_counted_beside_a_public_folder_under_its_number() {
    use mailcraft_model::Event;
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public = listing();
    let row = |id: &str| Calendar { id: 900, origin: Origin { account, id: id.into(), ..Default::default() }, ..Default::default() };
    s.mailbox.calendars.insert(0, Calendar { group: mailcraft_model::PUBLIC_GROUP.into(), ..row("pf-holidays") });
    s.mailbox.calendars.push(row("https://dav.example.org/calendars/ada/work/"));
    let origin = Origin { account, ..Default::default() };
    s.mailbox.events.insert(901, std::sync::Arc::new(Event { id: 901, calendar: 900, title: "Not sent".into(), origin, ..Default::default() }));
    s.mailbox.event_changes.push(EventChange { account, kind: EventChangeKind::Create, event: 901, token: "t".into(), ..Default::default() });
    assert_eq!(crate::cmd::dav_sync::waiting(&s, account, None).0, 1);
    assert!(crate::cmd::dav_sync::waiting_events(&s.mailbox).contains(&901));
}

#[test]
fn an_orphaned_mirror_with_the_events_own_account_stays_read_only() {
    let mut s = Session::at(mailcraft_model::Mailbox::default(), 0, 0);
    let missing = 9_999;
    let calendar = 9_001;
    s.mailbox.calendars.push(Calendar {
        id: calendar,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: missing, id: "pf-team".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar,
            title: "Team meeting".into(),
            origin: Origin { account: missing, id: "ev-team".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();

    assert!(super::holds_on_mirror(&s.mailbox, s.mailbox.event(event).unwrap()));
    assert!(crate::cmd::remote::writable_of(&s.mailbox, calendar, missing).is_err());
    let said = s.run("calendar.forward", &json!({"id": event, "to": ["bo@example.org"], "send": true})).unwrap_err().to_string();
    assert!(said.contains("public folder"), "{said}");
}

#[test]
fn an_orphaned_mirror_is_never_the_local_calendar_home() {
    let mut s = Session::at(mailcraft_model::Mailbox::default(), 0, 0);
    let mirror = 9_001;
    s.mailbox.calendars.push(Calendar {
        id: mirror,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: 9_999, id: "pf-team".into(), ..Default::default() },
        ..Default::default()
    });

    s.view.in_calendar = mirror;
    assert_eq!(crate::cmd::calendar::current_calendar(&s), 0, "the selected mirror is not a local home");
    s.view.in_calendar = 0;
    assert_eq!(crate::cmd::calendar::current_calendar(&s), 0, "the mirror is not the fallback either");
    let home = crate::cmd::calendar::own_calendar_or_new(&mut s).unwrap();
    assert_ne!(home, mirror);
    assert!(s.mailbox.calendar(home).is_some_and(|c| c.origin.account == 0));
}

/// A full table, an ordinary calendar a sync removed beside the mirror of the same folder, and
/// another shown folder downloaded since the snapshot: the removed row gives up its place, as
/// the mirror doesn't answer for it (#3184 review).
#[test]
fn a_mirror_does_not_stand_in_for_the_ordinary_calendar_removed_beside_it() {
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (s, account) = session();
    let mut then = s.mailbox.clone();
    for (id, name) in [("pf-x", "Team"), ("pf-y", "Rooms")] {
        let pick = PublicFolder { id: id.into(), name: name.into(), kind: PublicFolderKind::Calendar };
        then.account_mut(account).unwrap().opened_public.push(pick);
    }
    let row = |id: u64, group: &str, folder: &str| Calendar {
        id,
        name: folder.into(),
        group: group.into(),
        origin: Origin { account, id: folder.into(), ..Default::default() },
        ..Default::default()
    };
    then.calendars.push(row(700, "", "pf-x"));
    then.calendars.push(row(710, mailcraft_model::PUBLIC_GROUP, "pf-x"));
    while then.calendars.len() < max {
        let id = 1000 + then.calendars.len() as u64;
        then.calendars.push(Calendar { id, name: format!("Own {id}"), ..Default::default() });
    }
    let mut now = then.clone();
    now.calendars.retain(|c| c.id != 700);
    now.calendars.push(row(601, mailcraft_model::PUBLIC_GROUP, "pf-y"));
    let stay = super::staying_calendars(&then, &now, &crate::undo::Touched::default());
    assert_eq!(stay.iter().map(|c| c.id).collect::<Vec<_>>(), [601]);
}

/// The same through a real undo of an unrelated step: the removed row's place goes to the other
/// shown folder's mirror, and what was downloaded into it is still there (#3184 review).
#[test]
fn undoing_an_unrelated_step_keeps_the_download_that_takes_the_removed_calendars_place() {
    let max = crate::cmd::remote::MAX_CALENDARS;
    let (mut s, account) = session();
    for (id, name) in [("pf-x", "Team"), ("pf-y", "Rooms")] {
        let pick = PublicFolder { id: id.into(), name: name.into(), kind: PublicFolderKind::Calendar };
        s.mailbox.account_mut(account).unwrap().opened_public.push(pick);
    }
    let row = |id: u64, group: &str, folder: &str| Calendar {
        id,
        name: folder.into(),
        group: group.into(),
        origin: Origin { account, id: folder.into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.calendars.push(row(700, "", "pf-x"));
    s.mailbox.calendars.push(row(710, mailcraft_model::PUBLIC_GROUP, "pf-x"));
    while s.mailbox.calendars.len() < max {
        let id = 100_000 + s.mailbox.calendars.len() as u64;
        s.mailbox.calendars.push(Calendar { id, name: format!("Own {id}"), ..Default::default() });
    }
    s.run("junk.add", &json!({"list": "safe", "entry": "z@example.org"})).unwrap();
    // (What a sync does after the step, outside any step of its own.)
    s.mailbox.calendars.retain(|c| c.id != 700);
    s.mailbox.calendars.push(row(601, mailcraft_model::PUBLIC_GROUP, "pf-y"));
    let cached = s
        .mailbox
        .add_event(mailcraft_model::Event {
            calendar: 601,
            origin: Origin { account, id: "ev-y".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.id == 601), "the downloaded mirror stays");
    assert_eq!(s.mailbox.events.get(&cached).map(|e| e.calendar), Some(601), "with its appointment");
}
