// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Listing an account's contacts folders for a script, and narrowing `people.list` to one
//! (#1275): whose a folder is, whether it may be changed here, and which one People shows alone.

use mailcraft_model::contact_sync::{FolderOwner, RemoteContactFolder};
use mailcraft_model::remote::{ContactsDownload, RemoteContact};
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::remote::apply_contacts;

const NOW: i64 = 1_790_000_000;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// One contact named `name` in `folder` of `account` (none: its main folder); the folder's id.
fn folder(s: &mut Session, account: u64, folder: Option<RemoteContactFolder>, name: &str) -> u64 {
    let email = s.mailbox.account(account).unwrap().email.clone();
    let contact = RemoteContact { id: name.replace(' ', "-"), display_name: name.into(), ..Default::default() };
    apply_contacts(s, &ContactsDownload { account, email, complete: true, contacts: vec![contact], folder, ..Default::default() }).unwrap();
    s.mailbox.contacts.values().find(|c| c.display_name == name).unwrap().folder
}

fn subfolder(id: &str, owner: FolderOwner, writable: bool) -> Option<RemoteContactFolder> {
    Some(RemoteContactFolder { id: id.into(), name: id.into(), owner, writable, ..Default::default() })
}

/// The sample with one Microsoft account (its main folder, a folder of its own and one it may
/// only read) and one Exchange server account (a public address book and a person's book).
fn session() -> (Session, u64, [u64; 3], u64, [u64; 2]) {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let ms = run(&mut s, "account.add", json!({"email": "ada@example.org", "incoming": {"host": "outlook.example.org"}, "auth": "oauth2"}))["id"]
        .as_u64()
        .unwrap();
    let main = folder(&mut s, ms, None, "Mo Main");
    let friends = folder(&mut s, ms, subfolder("Friends", FolderOwner::Own, true), "Fay Friend");
    let board = folder(&mut s, ms, subfolder("Board", FolderOwner::Own, false), "Bea Board");
    let ex = run(
        &mut s,
        "account.add",
        json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
    )["id"]
        .as_u64()
        .unwrap();
    let phones = folder(&mut s, ex, subfolder("pf-phones", FolderOwner::Public, false), "Front desk");
    let bob = folder(&mut s, ex, subfolder("bob-books", FolderOwner::Person("bob@example.org".into()), true), "Bob's People");
    (s, ms, [main, friends, board], ex, [phones, bob])
}

fn row(s: &mut Session, account: u64) -> Vec<Value> {
    run(s, "people.folders", json!({"account": account}))["folders"].as_array().unwrap().clone()
}

#[test]
fn an_accounts_folders_are_listed_with_whose_they_are_and_what_may_change() {
    let (mut s, ms, _, ex, [phones, bob]) = session();
    let ms_rows = row(&mut s, ms);
    let own: Vec<(&str, &str, bool)> =
        ms_rows.iter().map(|f| (f["owner"].as_str().unwrap(), f["name"].as_str().unwrap(), f["writable"].as_bool().unwrap())).collect();
    assert_eq!(own, [("own", "Board", false), ("own", "Contacts", true), ("own", "Friends", true)]);
    let here = run(&mut s, "people.folders", json!({"account": "here"}));
    assert_eq!(here["folders"].as_array().unwrap().len(), 0, "contacts on this computer belong to no folder");
    let on_ex: Vec<Value> = row(&mut s, ex);
    let public = on_ex.iter().find(|f| f["id"] == json!(phones)).unwrap();
    assert_eq!((public["owner"].clone(), public["writable"].clone(), public["shown"].clone()), (json!("public"), json!(false), json!(false)));
    let person = on_ex.iter().find(|f| f["id"] == json!(bob)).unwrap();
    assert_eq!(
        (person["owner"].clone(), person["address"].clone(), person["writable"].clone()),
        (json!("person"), json!("bob@example.org"), json!(true))
    );
    let all = run(&mut s, "people.folders", json!({"account": "all"}))["folders"].as_array().unwrap().clone();
    assert_eq!(all.len(), 5);
    assert!(all.iter().all(|f| f["accountName"].is_string()), "every folder says whose it is");
}

#[test]
fn the_folder_people_shows_alone_is_marked_and_follows_the_account() {
    let (mut s, ms, [_, friends, _], _, _) = session();
    run(&mut s, "view.peopleAccount", json!({"value": ms}));
    assert_eq!(row(&mut s, ms).iter().filter(|f| f["shown"].as_bool().unwrap()).count(), 0);
    run(&mut s, "view.peopleFolder", json!({"value": friends}));
    assert_eq!(row(&mut s, ms).iter().find(|f| f["id"] == json!(friends)).unwrap()["shown"], true);
    // An account that no longer shows alone marks nothing.
    run(&mut s, "view.peopleAccount", json!({"value": "all"}));
    let all = run(&mut s, "people.folders", json!({"account": "all"}))["folders"].as_array().unwrap().clone();
    assert_eq!(all.iter().filter(|f| f["shown"].as_bool().unwrap()).count(), 0);
}

#[test]
fn a_list_can_narrow_to_one_folder_and_refuses_what_is_not_theres() {
    let (mut s, ms, [main, friends, _], ex, [phones, _]) = session();
    run(&mut s, "view.peopleAccount", json!({"value": ms}));
    let names = |out: &Value| out["contacts"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let only = run(&mut s, "people.list", json!({"account": ms, "folder": friends}));
    assert_eq!(names(&only), ["Fay Friend"]);
    assert_eq!(only["folder"], json!(friends));
    assert_eq!(only["contacts"][0]["folder"], json!(friends), "a row says where its contact is kept");
    // Without an account the shown one is asked, so the folder may go unnamed with it.
    assert_eq!(names(&run(&mut s, "people.list", json!({"folder": friends}))), ["Fay Friend"]);
    assert_eq!(names(&run(&mut s, "people.list", json!({"account": ms, "folder": main}))), ["Mo Main"]);
    // A folder of another account, of all accounts or of this computer is refused, not empty.
    assert!(s.run("people.list", &json!({"account": ex, "folder": friends})).is_err());
    assert!(s.run("people.list", &json!({"account": "all", "folder": friends})).is_err());
    assert!(s.run("people.list", &json!({"account": "here", "folder": friends})).is_err());
    for junk in [json!("x"), json!(0), json!(-3), json!(999_999)] {
        assert!(s.run("people.list", &json!({"account": ms, "folder": junk})).is_err(), "{junk}");
    }
    // A public book narrows the same way.
    assert_eq!(names(&run(&mut s, "people.list", json!({"account": ex, "folder": phones}))), ["Front desk"]);
}

#[test]
fn the_account_a_folder_row_names_is_the_one_the_owner_gave_it() {
    let (mut s, _, _, ex, _) = session();
    // An account added without a name is known by its address.
    let first = row(&mut s, ex).remove(0);
    assert_eq!(first["accountName"], json!("ben@example.org"));
    run(&mut s, "account.edit", json!({"id": ex, "name": "Example Server"}));
    let first = row(&mut s, ex).remove(0);
    assert_eq!(first["accountName"], json!("Example Server"), "the row names the account the way the folder pane does");
    // (A name of nothing but spaces is no name: as in the folder pane, the address stands.)
    s.mailbox.account_mut(ex).unwrap().name = "   ".to_owned();
    assert_eq!(row(&mut s, ex).remove(0)["accountName"], json!("ben@example.org"), "spaces are no name: the address stands");
}

#[test]
fn the_folder_in_view_still_narrows_the_list_without_a_folder_param() {
    let (mut s, ms, [_, friends, _], _, _) = session();
    run(&mut s, "view.peopleAccount", json!({"value": ms}));
    run(&mut s, "view.peopleFolder", json!({"value": friends}));
    let shown = run(&mut s, "people.list", json!({}));
    assert_eq!(shown["contacts"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Fay Friend"]);
    assert_eq!(shown["folder"], Value::Null, "the answer only names a folder the caller asked for");
    // An explicit account overrules the folder in view, as it always did.
    let all = run(&mut s, "people.list", json!({"account": ms}));
    assert_eq!(all["contacts"].as_array().unwrap().len(), 3);
}
