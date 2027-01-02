// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #482: a shared mailbox opened through an Exchange server account: what it is, which server and
//! sign-in it uses (its owner's, as they are now), what a run names, and that its folders and mail
//! are its own.

use std::sync::Arc;

use mailcraft_model::sync::{EwsFolderDeltas, EwsMailResult, EwsMessagePage, EwsSignature, GraphFolder, GraphMessage, ServerMessage};
use mailcraft_model::{AccountKind, Address, FolderKind, Id, KeepOffline, Mailbox, Message};
use serde_json::json;

use crate::Session;
use crate::cmd::ews_mail::{apply_ews_mail, ews_fetch_request, ews_mail_request, ews_resolve_request_for};

const OWNER: &str = "ada@example.org";
const SHARED: &str = "support@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let owner = s.run("account.add", &json!({"email": OWNER, "kind": "exchange", "ews": {"url": URL, "username": "CORP\\ada"}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    (s, owner)
}

fn add(s: &mut Session, owner: Id, address: &str) -> Id {
    s.run("account.addSharedMailbox", &json!({"account": owner, "address": address})).unwrap()["id"].as_u64().unwrap()
}

fn folder(id: &str, name: &str, kind: FolderKind) -> GraphFolder {
    GraphFolder { id: id.into(), name: name.into(), kind, ..Default::default() }
}

#[test]
fn a_shared_mailbox_opens_under_an_exchange_server_account_with_its_owners_server_and_sign_in() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let a = s.mailbox.account(id).unwrap();
    assert_eq!((a.kind, a.shared_of, a.email.as_str()), (AccountKind::Exchange, Some(owner), SHARED));
    let server = a.ews.as_ref().expect("a server of its own to keep its folder list's state in");
    assert_eq!((server.url.as_str(), server.username.as_str()), (URL, "CORP\\ada"), "the owner's server, signed in as the owner");
    assert!(server.hierarchy.is_empty());
    assert_eq!(s.mailbox.ews_owner_of(id).map(|o| o.id), Some(owner));
    assert!(s.mailbox.owner_of(id).is_none(), "no Microsoft account reads it");
    // It has the standard folders to begin with, as any account has.
    assert!(s.mailbox.folder_of_kind(id, FolderKind::Inbox).is_some());
}

#[test]
fn an_owner_that_signs_in_with_its_address_signs_the_shared_mailbox_in_with_that_address_not_its_own() {
    let mut s = Session::empty();
    let owner = s.run("account.add", &json!({"email": OWNER, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    let id = add(&mut s, owner, SHARED);
    assert_eq!(s.mailbox.account(id).unwrap().ews.as_ref().map(|e| e.username.as_str()), Some(OWNER));
    let request = ews_mail_request(&s, id, false).unwrap();
    assert_eq!((request.username.as_str(), request.email.as_str(), request.mailbox.as_str()), (OWNER, SHARED, SHARED));
}

#[test]
fn what_cannot_open_a_shared_mailbox_is_refused() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let refuse = |s: &mut Session, params: serde_json::Value| s.run("account.addSharedMailbox", &params).unwrap_err().to_string();
    assert!(refuse(&mut s, json!({"account": owner, "address": SHARED})).contains("already here"));
    assert!(refuse(&mut s, json!({"account": owner, "address": OWNER})).contains("own address"));
    assert!(refuse(&mut s, json!({"account": id, "address": "other@example.org"})).contains("shared mailbox can't open another"));
    assert!(refuse(&mut s, json!({"account": owner, "address": "not an address"})).contains("isn't an e-mail address"));
    let local = s.mailbox.local_account();
    assert!(refuse(&mut s, json!({"account": local, "address": "other@example.org"})).contains("Microsoft Graph or is an Exchange server account"));
    assert_eq!(s.mailbox.shared_mailboxes(owner).len(), 1);
}

#[test]
fn an_exchange_account_whose_server_cannot_be_used_opens_nothing() {
    let (mut s, owner) = session();
    s.mailbox.account_mut(owner).unwrap().ews.as_mut().unwrap().url = "http://exchange.example.org/EWS".into();
    let why = s.run("account.addSharedMailbox", &json!({"account": owner, "address": SHARED})).unwrap_err().to_string();
    assert!(why.contains("server address that can be used"), "{why}");
}

#[test]
fn a_run_for_the_shared_mailbox_names_it_and_uses_the_owners_server_as_it_is_now() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    // The owner trusts a certificate after the shared mailbox was opened: the shared mailbox's
    // runs trust it too, and the copy it was made with can't have drifted.
    s.mailbox.account_mut(owner).unwrap().ews.as_mut().unwrap().trusted = "ab".repeat(32);
    let request = ews_mail_request(&s, id, false).unwrap();
    assert_eq!((request.mailbox.as_str(), request.email.as_str(), request.url.as_str()), (SHARED, SHARED, URL));
    assert_eq!((request.username.as_str(), request.trusted.len()), ("CORP\\ada", 64));
    // The owner's own runs name no mailbox.
    assert!(ews_mail_request(&s, owner, false).unwrap().mailbox.is_empty());
    // A message fetched whole is fetched at the owner's server, signed in as the owner.
    let fetch = ews_fetch_request(&s, id, None, 10).unwrap();
    assert_eq!((fetch.url.as_str(), fetch.username.as_str(), fetch.trusted.len()), (URL, "CORP\\ada", 64));
}

/// An owner with no user name of its own signs in with its address, and a run says the name it signed
/// in as: the shared mailbox's run says the owner's, and what it brings is taken in (#2153 review).
#[test]
fn a_shared_mailboxs_run_is_taken_in_when_its_owner_signs_in_with_its_address() {
    let mut s = Session::empty();
    let owner = s.run("account.add", &json!({"email": OWNER, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    let id = add(&mut s, owner, SHARED);
    let request = ews_mail_request(&s, id, false).unwrap();
    assert_eq!((request.username.as_str(), request.email.as_str()), (OWNER, SHARED));
    let listed = || EwsFolderDeltas { changed: vec![folder("SHARED-INBOX", "Inbox", FolderKind::Inbox)], afresh: true, ..Default::default() };
    // (A run signed in under another name is still refused, the shared mailbox's own address too.)
    for other in ["eve@example.org", SHARED] {
        assert!(apply_ews_mail(&mut s, EwsMailResult { username: other.into(), ..result(id, SHARED, listed()) }).is_err(), "{other}");
    }
    apply_ews_mail(&mut s, EwsMailResult { username: request.username, ..result(id, SHARED, listed()) }).unwrap();
    assert!(s.mailbox.folder_by_server(id, "SHARED-INBOX").is_some());
}

#[test]
fn a_shared_mailbox_with_no_address_is_never_read_as_its_owners_mailbox() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    // A mailbox file can say anything: a shared mailbox whose address is blank would name no
    // mailbox, and a run of it would read the owner's own.
    s.mailbox.account_mut(id).unwrap().email = "  ".into();
    let why = ews_mail_request(&s, id, false).unwrap_err().to_string();
    assert!(why.contains("no address"), "{why}");
    assert!(ews_fetch_request(&s, id, None, 10).is_err());
    assert!(ews_resolve_request_for(&s, id, &["Zoe".into()]).is_err());
    // The owner's own runs name no mailbox, as before.
    assert!(ews_mail_request(&s, owner, false).unwrap().mailbox.is_empty());
}

fn result(account: Id, email: &str, folders: EwsFolderDeltas) -> EwsMailResult {
    EwsMailResult {
        account,
        email: email.into(),
        url: URL.into(),
        folders: Some(folders),
        hierarchy: "H1".into(),
        partial: true,
        ..Default::default()
    }
}

#[test]
fn the_shared_mailboxes_folders_and_mail_are_its_own_and_the_owners_are_not_touched() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    // The same server ids in both mailboxes (a server's ids are its mailbox's): two accounts, two sets.
    let list = vec![folder("F1", "Inbox", FolderKind::Inbox), folder("F5", "Projects", FolderKind::Custom)];
    apply_ews_mail(&mut s, result(owner, OWNER, EwsFolderDeltas { changed: list.clone(), afresh: true, ..Default::default() })).unwrap();
    apply_ews_mail(&mut s, result(id, SHARED, EwsFolderDeltas { changed: list, afresh: true, ..Default::default() })).unwrap();
    let page = EwsMessagePage {
        folder: "F1".into(),
        messages: vec![GraphMessage {
            server: ServerMessage { id: "M1".into(), folder: "F1".into(), change_key: "CK".into(), ..Default::default() },
            message_id: "m1@example.org".into(),
            subject: "For the team".into(),
            from: Address::new("Zoe", "zoe@example.org"),
            received: 1_000,
            ..Default::default()
        }],
        afresh: true,
        last: true,
        ..Default::default()
    };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], ..result(id, SHARED, EwsFolderDeltas::default()) }).unwrap();
    let mine = s.mailbox.folder_by_server(owner, "F1").unwrap();
    let theirs = s.mailbox.folder_by_server(id, "F1").unwrap();
    assert_ne!(mine, theirs);
    assert_eq!(s.mailbox.count(theirs), 1);
    assert_eq!(s.mailbox.count(mine), 0, "the owner's Inbox did not get the shared mailbox's mail");
    assert_eq!(s.mailbox.account(id).unwrap().ews.as_ref().map(|e| e.hierarchy.as_str()), Some("H1"));
    assert!(s.mailbox.account(owner).unwrap().ews.as_ref().is_some_and(|e| e.hierarchy == "H1"), "each has its own state");
}

#[test]
fn a_result_for_another_mailbox_or_another_server_is_not_taken_in_by_the_shared_one() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let wrong_mailbox = result(id, OWNER, EwsFolderDeltas::default());
    assert!(apply_ews_mail(&mut s, wrong_mailbox).is_err());
    let wrong_server = EwsMailResult { url: "https://other.example.org/EWS/Exchange.asmx".into(), ..result(id, SHARED, EwsFolderDeltas::default()) };
    assert!(apply_ews_mail(&mut s, wrong_server).is_err());
}

#[test]
fn a_shared_mailbox_closes_with_what_is_kept_of_it_and_goes_with_its_owner() {
    let (mut s, owner) = session();
    let first = add(&mut s, owner, SHARED);
    let second = add(&mut s, owner, "sales@example.org");
    s.run("account.removeSharedMailbox", &json!({"address": SHARED})).unwrap();
    assert!(s.mailbox.account(first).is_none() && s.mailbox.account(second).is_some());
    assert!(s.mailbox.account(owner).is_some());
    s.run("account.remove", &json!({"id": owner})).unwrap();
    assert!(s.mailbox.account(second).is_none(), "a shared mailbox can't outlive the account that reads it");
}

#[test]
fn a_shared_mailbox_survives_a_save_and_a_reopen() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let json = serde_json::to_string(&s.mailbox.account(id).unwrap()).unwrap();
    let back: mailcraft_model::Account = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, s.mailbox.account(id).unwrap());
    assert_eq!((back.kind, back.shared_of), (AccountKind::Exchange, Some(owner)));
}

/// A server the owner never chose.
const ELSEWHERE: &str = "https://elsewhere.example.com/EWS/Exchange.asmx";

/// The owner's password goes only to the server the owner chose: the shared mailbox's own copy of
/// the settings can't be edited by itself, is never where a request goes, and while the owner's
/// settings can't be used (as a mailbox file can bring) the shared mailbox isn't asked for at all.
#[test]
fn the_owners_password_never_goes_where_the_shared_mailboxs_own_settings_say() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    // Not through account.edit: neither its server nor its certificate.
    let why = s.run("account.edit", &json!({"id": id, "ews": {"url": ELSEWHERE}})).unwrap_err().to_string();
    assert!(why.contains("server settings of the account it is opened through"), "{why}");
    assert!(s.run("account.edit", &json!({"id": id, "ews": {"trusted": "ab".repeat(32)}})).is_err());
    assert!(s.run("account.forgetEwsCertificate", &json!({"id": id})).is_err());
    let copy = s.mailbox.account(id).unwrap().ews.clone().unwrap();
    assert_eq!((copy.url.as_str(), copy.trusted.as_str()), (URL, ""));
    // A mailbox file can say anything: its copy names another server, and trusts another
    // certificate. Every request still goes to the owner's, trusting what the owner trusts.
    {
        let copy = s.mailbox.account_mut(id).unwrap().ews.as_mut().unwrap();
        (copy.url, copy.trusted) = (ELSEWHERE.into(), "ef".repeat(32));
    }
    let run = ews_mail_request(&s, id, false).unwrap();
    let fetch = ews_fetch_request(&s, id, None, 10).unwrap();
    let names = ews_resolve_request_for(&s, id, &["Zoe".into()]).unwrap();
    for (url, username, trusted) in
        [(&run.url, &run.username, &run.trusted), (&fetch.url, &fetch.username, &fetch.trusted), (&names.url, &names.username, &names.trusted)]
    {
        assert_eq!((url.as_str(), username.as_str(), trusted.as_str()), (URL, "CORP\\ada", ""));
    }
    // And the owner's can't be used: refused, whatever the copy says.
    s.mailbox.account_mut(owner).unwrap().ews.as_mut().unwrap().url = "http://exchange.example.org/EWS".into();
    let why = ews_mail_request(&s, id, false).unwrap_err().to_string();
    assert!(why.contains(OWNER) && why.contains("server address that can be used"), "{why}");
    assert!(ews_fetch_request(&s, id, None, 10).is_err());
    assert!(ews_resolve_request_for(&s, id, &["Zoe".into()]).is_err());
    assert!(s.run("sync.ewsRequest", &json!({"account": id})).is_err());
    // An answer that says it came from the copy's server is not taken in either.
    let answer = EwsMailResult { url: ELSEWHERE.into(), ..result(id, SHARED, EwsFolderDeltas::default()) };
    assert!(apply_ews_mail(&mut s, answer).is_err());
    // Nor with its owner gone (a file can say that too).
    s.mailbox.account_mut(id).unwrap().shared_of = Some(999_999);
    let why = ews_mail_request(&s, id, false).unwrap_err().to_string();
    assert!(why.contains("whose account is gone"), "{why}");
}

/// The copy follows what the owner changes while nothing of the shared mailbox is here; once its
/// mail is, the owner's server and user name stay (its ids are that server's, for that user), and
/// what makes no other mailbox (a certificate to trust) still follows.
#[test]
fn the_shared_mailbox_follows_its_owners_server_until_its_mail_is_here() {
    const MOVED: &str = "https://mail2.example.org/EWS/Exchange.asmx";
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    s.mailbox.account_mut(id).unwrap().ews.as_mut().unwrap().hierarchy = "H0".into();
    s.run("account.edit", &json!({"id": owner, "ews": {"url": MOVED, "username": "CORP\\ada2"}})).unwrap();
    let copy = s.mailbox.account(id).unwrap().ews.clone().unwrap();
    assert_eq!(
        (copy.url.as_str(), copy.username.as_str(), copy.hierarchy.as_str()),
        (MOVED, "CORP\\ada2", ""),
        "another mailbox's state is forgotten"
    );
    assert_eq!(ews_mail_request(&s, id, false).unwrap().url, MOVED);
    let inbox = EwsFolderDeltas { changed: vec![folder("F1", "Inbox", FolderKind::Inbox)], afresh: true, ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { url: MOVED.into(), ..result(id, SHARED, inbox) }).unwrap();
    for change in [json!({"url": URL}), json!({"username": "CORP\\zoe"})] {
        let why = s.run("account.edit", &json!({"id": owner, "ews": change})).unwrap_err().to_string();
        assert!(why.contains("a shared mailbox opened through it has mail here"), "{why}");
    }
    assert_eq!(s.mailbox.account(owner).unwrap().ews.as_ref().unwrap().url, MOVED);
    s.run("account.edit", &json!({"id": owner, "ews": {"trusted": "cd".repeat(32)}})).unwrap();
    let copy = s.mailbox.account(id).unwrap().ews.clone().unwrap();
    assert_eq!((copy.trusted, copy.hierarchy.as_str()), ("cd".repeat(32), "H1"), "the same mailbox: its state stays");
}

/// An owner whose server address can't be used (a mailbox file can bring one) is put right though a
/// shared mailbox opened through it has mail here, as it is when its own mail is (#2153 review).
/// Another user name with it is still another mailbox, and refused.
#[test]
fn an_owners_unusable_server_address_is_put_right_though_its_shared_mailbox_has_mail() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let inbox = EwsFolderDeltas { changed: vec![folder("F1", "Inbox", FolderKind::Inbox)], afresh: true, ..Default::default() };
    apply_ews_mail(&mut s, result(id, SHARED, inbox)).unwrap();
    s.mailbox.account_mut(owner).unwrap().ews.as_mut().unwrap().url = "http://exchange.example.org/EWS".into();
    assert!(ews_mail_request(&s, id, false).is_err());
    let why = s.run("account.edit", &json!({"id": owner, "ews": {"url": URL, "username": "CORP\\zoe"}})).unwrap_err().to_string();
    assert!(why.contains("a shared mailbox opened through it has mail here"), "{why}");
    s.run("account.edit", &json!({"id": owner, "ews": {"url": URL}})).unwrap();
    assert_eq!(ews_mail_request(&s, id, false).unwrap().url, URL);
    assert_eq!(s.mailbox.account(id).unwrap().ews.as_ref().unwrap().url, URL, "the copy shown follows");
}

/// An online archive opens no shared mailbox, whatever server a file gives it, and is no shared
/// mailbox's owner; nor does a shared mailbox have an online archive to show or hide (#2153 review).
#[test]
fn an_online_archive_opens_no_shared_mailbox_and_a_shared_mailbox_has_no_archive() {
    let (mut s, owner) = session();
    let archive = s.mailbox.add_archive(owner).unwrap();
    let settings = s.mailbox.account(owner).unwrap().ews.clone();
    s.mailbox.account_mut(archive).unwrap().ews = settings;
    let why = s.run("account.addSharedMailbox", &json!({"account": archive, "address": SHARED})).unwrap_err().to_string();
    assert!(why.contains("Microsoft Graph or is an Exchange server account"), "{why}");
    // None named: the account is taken, though a file lists its archive first.
    let at = s.mailbox.accounts.iter().position(|a| a.id == archive).unwrap();
    let first = s.mailbox.accounts.remove(at);
    s.mailbox.accounts.insert(0, first);
    let id = s.run("account.addSharedMailbox", &json!({"address": SHARED})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.ews_owner_of(id).map(|o| o.id), Some(owner));
    for command in ["account.archive.show", "account.archive.hide"] {
        let why = s.run(command, &json!({"account": id})).unwrap_err().to_string();
        assert!(why.contains("only an Exchange server account has an online archive"), "{command}: {why}");
    }
    s.mailbox.account_mut(id).unwrap().shared_of = Some(archive);
    assert!(s.mailbox.ews_owner_of(id).is_none() && ews_mail_request(&s, id, false).is_err());
}

/// A Microsoft account's shared mailbox is edited as before with Exchange server settings given:
/// it has none, and they are left out (#2153 review).
#[test]
fn a_microsoft_shared_mailbox_is_edited_though_exchange_settings_are_given() {
    let mut s = Session::empty();
    let owner = s.run("account.add", &json!({"email": OWNER, "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let id = add(&mut s, owner, SHARED);
    s.run("account.edit", &json!({"id": id, "name": "Support", "ews": {"url": URL}})).unwrap();
    let a = s.mailbox.account(id).unwrap();
    assert_eq!((a.name.as_str(), a.kind), ("Support", AccountKind::Microsoft));
    assert!(a.ews.is_none());
}

/// What a shared mailbox takes from the account it is opened through (#143, #503): the mail to keep
/// offline and asking before deleting a conversation follow an Exchange server owner's as they
/// follow a Microsoft account's, and can't be set on the shared mailbox.
#[test]
fn a_shared_mailbox_follows_its_exchange_owners_settings() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    assert_eq!(s.mailbox.opened_through(id).map(|o| o.id), Some(owner));
    s.run("account.edit", &json!({"id": owner, "keepOffline": "1w", "askBeforeDeletingConversation": false})).unwrap();
    assert_eq!(s.mailbox.keep_offline_of(id), KeepOffline::Week1);
    assert!(!s.mailbox.asks_before_deleting_conversation(id));
    let why = s.run("account.edit", &json!({"id": id, "keepOffline": "all"})).unwrap_err().to_string();
    assert!(why.contains("opened through"), "{why}");
    let why = s.run("account.edit", &json!({"id": id, "askBeforeDeletingConversation": true})).unwrap_err().to_string();
    assert!(why.contains("opened through"), "{why}");
    let listed = s.run("account.list", &json!({})).unwrap();
    let it = listed["accounts"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap().clone();
    assert_eq!((it["keepOffline"].as_str(), it["askBeforeDeletingConversation"].as_bool()), (Some("1w"), Some(false)), "as its owner's");
}

/// A MailCraft from before shared mailboxes of Exchange server accounts (#2153 review) must not read
/// one as an Exchange server account of its own: its copy of the owner's settings would sign in as
/// the owner, with no mailbox named, and read the owner's own mail into it. It is written with a
/// kind of its own, as an online archive is, which such a version keeps whole as a kind it doesn't
/// know and never keeps in step; read back here, it is the shared mailbox it was.
#[test]
fn an_older_build_reads_a_shared_exchange_mailbox_as_a_kind_it_does_not_know() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let written = serde_json::to_value(&s.mailbox).unwrap();
    let accounts = written["accounts"].as_array().unwrap();
    let kind_of = |id: Id| accounts.iter().find(|a| a["id"] == json!(id)).unwrap()["kind"].clone();
    assert_eq!(kind_of(id), "exchangeShared");
    assert_eq!(kind_of(owner), "exchange", "its owner is written as it always was");
    // What a version without them makes of that kind: one it doesn't know, never kept in step.
    let older = serde_json::from_value::<AccountKind>(json!("exchangeShared")).unwrap();
    assert_eq!(older, AccountKind::Unknown);
    assert!(!older.has_server());
    let mut read: Mailbox = serde_json::from_value(written).unwrap();
    assert!(read.repair().is_empty(), "{:?}", read.repair());
    let back = read.account(id).unwrap();
    assert_eq!((back.kind, back.shared_of, back.email.as_str()), (AccountKind::Exchange, Some(owner), SHARED));
    assert!(back.as_written.is_none(), "read as what it is, not kept as a stranger's");
    assert_eq!(read.ews_owner_of(id).map(|o| o.id), Some(owner));
}

/// A message of the owner's Inbox as a run brings it: by the owner's server ids.
fn on_owners_server(s: &mut Session, owner: Id) -> Id {
    apply_ews_mail(
        s,
        result(
            owner,
            OWNER,
            EwsFolderDeltas { changed: vec![folder("OWNER-INBOX", "Inbox", FolderKind::Inbox)], afresh: true, ..Default::default() },
        ),
    )
    .unwrap();
    let inbox = s.mailbox.folder_by_server(owner, "OWNER-INBOX").unwrap();
    let id = s.mailbox.alloc_id();
    let server = ServerMessage { id: "OWNER-ITEM".into(), folder: "OWNER-INBOX".into(), change_key: "CK".into(), ..Default::default() };
    let m = Message { id, account: owner, folder: inbox, subject: "Kickoff".into(), server: Some(server), ..Default::default() };
    s.mailbox.messages.insert(id, Arc::new(m));
    id
}

/// Mail moved from the owner's mailbox into a shared mailbox keeps the owner's server id until the
/// server moves it. When the shared mailbox goes (removed by its owner, or by the window when its
/// server won't open it), that mail goes back where the owner's server still has it, as mail moved
/// into an online archive does, rather than going with it: the owner's reads would never bring it
/// back, as nothing changed on the server (#2153 review). The shared mailbox's own mail goes.
#[test]
fn removing_a_shared_mailbox_puts_back_what_was_moved_into_it_from_its_owners_mailbox() {
    for how in ["account.removeSharedMailbox", "Mailbox::remove_account"] {
        let (mut s, owner) = session();
        let id = add(&mut s, owner, SHARED);
        let moved = on_owners_server(&mut s, owner);
        let owners_inbox = s.mailbox.folder_by_server(owner, "OWNER-INBOX").unwrap();
        let shared_inbox = s.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
        s.mailbox.move_message(moved, shared_inbox).unwrap();
        let m = s.mailbox.message(moved).unwrap();
        assert_eq!((m.account, m.folder), (id, shared_inbox), "{how}: in the shared mailbox now");
        assert_eq!(m.server.as_ref().map(|s| s.folder.as_str()), Some("OWNER-INBOX"), "{how}: the server hasn't moved it");
        // And mail of the shared mailbox's own, which goes with it.
        let own = s.mailbox.alloc_id();
        let server = ServerMessage { id: "SHARED-ITEM".into(), folder: "SHARED-INBOX".into(), ..Default::default() };
        s.mailbox.messages.insert(
            own,
            Arc::new(Message { id: own, account: id, folder: shared_inbox, subject: "Theirs".into(), server: Some(server), ..Default::default() }),
        );
        if how == "Mailbox::remove_account" {
            s.mailbox.remove_account(id).unwrap();
        } else {
            s.run(how, &json!({"id": id})).unwrap();
        }
        assert!(s.mailbox.account(id).is_none(), "{how}");
        let back = s.mailbox.message(moved).unwrap_or_else(|| panic!("{how}: the moved message was dropped"));
        assert_eq!((back.account, back.folder), (owner, owners_inbox), "{how}: back where the owner's server has it");
        assert!(s.mailbox.message(own).is_none(), "{how}: the shared mailbox's own mail went with it");
    }
}

/// Only what was moved in from the owner's mailbox goes back to it, whatever the ids say: a server
/// may give a folder of the shared mailbox the id of one of the owner's, and mail the shared
/// mailbox downloaded itself goes with it, never into the owner's account (#2153 review).
#[test]
fn a_shared_mailboxs_own_mail_never_goes_to_its_owner_even_under_the_same_folder_id() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let moved = on_owners_server(&mut s, owner);
    let owners_inbox = s.mailbox.folder_by_server(owner, "OWNER-INBOX").unwrap();
    let shared_inbox = s.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
    // Theirs, under the folder id of the owner's Inbox; one moved out to the owner's and back.
    let theirs = |s: &mut Session, item: &str| {
        let own = s.mailbox.alloc_id();
        let server = ServerMessage { id: item.into(), folder: "OWNER-INBOX".into(), ..Default::default() };
        let m = Message { id: own, account: id, folder: shared_inbox, subject: "Theirs".into(), server: Some(server), ..Default::default() };
        s.mailbox.messages.insert(own, Arc::new(m));
        own
    };
    let (own, there_and_back) = (theirs(&mut s, "SHARED-ITEM"), theirs(&mut s, "SHARED-ITEM-2"));
    let holder = |s: &Session, m: Id| s.mailbox.message(m).unwrap().server.as_ref().unwrap().held_by;
    s.mailbox.move_message(there_and_back, owners_inbox).unwrap();
    assert_eq!(holder(&s, there_and_back), Some(id), "the shared mailbox still has it");
    s.mailbox.move_message(there_and_back, shared_inbox).unwrap();
    assert_eq!(holder(&s, there_and_back), None, "back where it is");
    s.mailbox.move_message(moved, shared_inbox).unwrap();
    assert_eq!(holder(&s, moved), Some(owner));
    // Kept in the file, so that removing it after a restart does the same.
    s.mailbox = serde_json::from_value(serde_json::to_value(&s.mailbox).unwrap()).unwrap();
    s.mailbox.remove_account(id).unwrap();
    let back = s.mailbox.message(moved).expect("the owner's own mail is kept");
    assert_eq!((back.account, back.folder), (owner, owners_inbox));
    assert_eq!(holder(&s, moved), None);
    for gone in [own, there_and_back] {
        assert!(s.mailbox.message(gone).is_none(), "the shared mailbox's own mail went with it");
    }
}

/// Moved in by way of this computer, or on into a second shared mailbox, it goes back to the mailbox
/// whose server has it, not away with the shared mailbox it was in last (#2153 review).
#[test]
fn mail_moved_in_by_a_detour_goes_back_to_the_mailbox_whose_server_has_it() {
    let (mut s, owner) = session();
    let (first, second) = (add(&mut s, owner, SHARED), add(&mut s, owner, "sales@example.org"));
    let inbox = |s: &Session, account: Id| s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    // The owner's, by way of a folder on this computer.
    let moved = on_owners_server(&mut s, owner);
    let here = s.mailbox.local_account();
    let kept = s.mailbox.add_folder(here, None, "Kept here").unwrap();
    s.mailbox.move_message(moved, kept).unwrap();
    s.mailbox.move_message(moved, inbox(&s, second)).unwrap();
    // The first shared mailbox's, into the second.
    apply_ews_mail(
        &mut s,
        result(
            first,
            SHARED,
            EwsFolderDeltas { changed: vec![folder("SHARED-INBOX", "Inbox", FolderKind::Inbox)], afresh: true, ..Default::default() },
        ),
    )
    .unwrap();
    let theirs = s.mailbox.alloc_id();
    let server = ServerMessage { id: "SHARED-ITEM".into(), folder: "SHARED-INBOX".into(), ..Default::default() };
    let m = Message { id: theirs, account: first, folder: inbox(&s, first), subject: "Theirs".into(), server: Some(server), ..Default::default() };
    s.mailbox.messages.insert(theirs, Arc::new(m));
    s.mailbox.move_message(theirs, inbox(&s, second)).unwrap();
    s.mailbox.remove_account(second).unwrap();
    let account_of = |s: &Session, m: Id| s.mailbox.message(m).map(|m| m.account);
    assert_eq!(account_of(&s, moved), Some(owner), "the owner's server has it");
    assert_eq!(account_of(&s, theirs), Some(first), "the first shared mailbox's has it");
}

/// Moved in, undone and done again, it is still the owner's server that has it.
#[test]
fn a_move_into_a_shared_mailbox_done_again_after_undo_still_goes_back_to_the_owner() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let moved = on_owners_server(&mut s, owner);
    let owners_inbox = s.mailbox.folder_by_server(owner, "OWNER-INBOX").unwrap();
    let shared_inbox = s.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"ids": [moved], "folder": shared_inbox})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.message(moved).unwrap().account, owner);
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(s.mailbox.message(moved).unwrap().account, id);
    s.mailbox.remove_account(id).unwrap();
    let back = s.mailbox.message(moved).expect("not lost with the shared mailbox");
    assert_eq!((back.account, back.folder), (owner, owners_inbox));
}

/// The same by way of a folder on this computer: undone, it lies there again with its server's
/// record, and the owner's mailbox still holds it. Done again, it is in the shared mailbox, and
/// still goes back to the owner with it (#2153 review).
#[test]
fn undoing_a_move_from_this_computer_into_a_shared_mailbox_keeps_what_its_server_said() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let moved = on_owners_server(&mut s, owner);
    let here = s.mailbox.local_account();
    let kept = s.mailbox.add_folder(here, None, "Kept here").unwrap();
    s.mailbox.move_message(moved, kept).unwrap();
    let shared_inbox = s.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"ids": [moved], "folder": shared_inbox})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    let m = s.mailbox.message(moved).unwrap();
    assert_eq!((m.account, m.folder, m.moving_out.is_some()), (here, kept, false));
    assert_eq!(m.server.as_ref().map(|s| (s.id.as_str(), s.held_by)), Some(("OWNER-ITEM", Some(owner))));
    s.run("edit.redo", &json!({})).unwrap();
    let m = s.mailbox.message(moved).unwrap();
    assert_eq!((m.account, m.folder, m.moving_out.is_some()), (id, shared_inbox, false));
    assert_eq!(m.server.as_ref().map(|s| (s.id.as_str(), s.held_by)), Some(("OWNER-ITEM", Some(owner))));
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.message(moved).unwrap().account, here);
    s.run("edit.redo", &json!({})).unwrap();
    s.mailbox.remove_account(id).unwrap();
    assert_eq!(s.mailbox.message(moved).map(|m| m.account), Some(owner), "not lost with the shared mailbox");
}

/// Removing the owner takes its shared mailboxes with it, and the mail moved into them goes with
/// the owner's: nothing is put back into an account that is going.
#[test]
fn removing_the_owner_takes_what_was_moved_into_its_shared_mailbox_with_it() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let moved = on_owners_server(&mut s, owner);
    let shared_inbox = s.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
    s.mailbox.move_message(moved, shared_inbox).unwrap();
    s.run("account.remove", &json!({"id": owner})).unwrap();
    assert!(s.mailbox.account(id).is_none() && s.mailbox.message(moved).is_none());
}

/// #962's calendars and contacts are an Exchange server account's own: a shared mailbox opened
/// through one has none read, neither by a Send/Receive nor by the calendar's own reads.
#[test]
fn a_shared_exchange_mailbox_has_no_calendar_or_contacts_read() {
    use crate::cmd::ews_directory::{Part, ews_directory_request};
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    let request = ews_mail_request(&s, id, false).unwrap();
    assert!(request.directory.is_none(), "a Send/Receive of the shared mailbox reads no calendar");
    for part in [Part::Whole, Part::Calendar] {
        assert!(ews_directory_request(&s, id, None, None, part, true).is_err(), "refused for the shared mailbox");
    }
    // The owner's are read as before.
    assert!(ews_mail_request(&s, owner, false).unwrap().directory.is_some());
    assert!(ews_directory_request(&s, owner, None, None, Part::Calendar, true).is_ok());
}

/// The signature Outlook on the web keeps (#484, read with #2165) is the signed-in user's: a shared
/// mailbox's run signs in as its owner, so it never asks for it (the owner's own run does), and a
/// result that brings one all the same makes no signature of the shared mailbox's.
#[test]
fn a_shared_mailboxs_run_never_reads_the_signature() {
    let (mut s, owner) = session();
    let id = add(&mut s, owner, SHARED);
    assert!(!ews_mail_request(&s, id, false).unwrap().signature, "not asked in the shared mailbox's run");
    assert!(ews_mail_request(&s, owner, false).unwrap().signature, "the owner's own run asks");
    let found = EwsSignature { html: "<div>Ada</div>".into(), text: "Ada".into(), on_new: true, on_reply: false };
    let before = s.mailbox.signatures.len();
    apply_ews_mail(&mut s, EwsMailResult { signature: Some(found), ..result(id, SHARED, EwsFolderDeltas::default()) }).unwrap();
    assert_eq!(s.mailbox.signatures.len(), before, "nothing taken in under the shared mailbox");
    assert_eq!(s.mailbox.account(id).and_then(|a| a.ews.as_ref()).map(|e| e.signature_seen), Some(0));
}
