// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The default account the owner chooses (#775): kept in the mailbox, the first account until one
//! is chosen or once it is removed, and never an account that can't be one.

use crate::*;

fn smtp() -> Option<Server> {
    Some(Server { host: "smtp.example.org".into(), ..Default::default() })
}

/// A, on this computer only; B and C on IMAP servers, C with no outgoing server; D a Microsoft
/// work account with a shared mailbox and an online archive. Their ids.
fn accounts() -> (Mailbox, [Id; 6]) {
    let mut mb = Mailbox::with_local_account("Ada Lovelace", "a@example.org");
    let a = mb.accounts[0].id;
    let b = mb.add_account(Account { email: "b@example.org".into(), kind: AccountKind::Imap, outgoing: smtp(), ..Default::default() });
    let c = mb.add_account(Account { email: "c@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    let oauth = OAuth { provider: OAuthProvider::Microsoft, directory: Directory::Organisation, ..Default::default() };
    let d = mb.add_account(Account { email: "d@example.org".into(), kind: AccountKind::Microsoft, oauth: Some(oauth), ..Default::default() });
    let shared = mb.add_shared_mailbox(d, "team@example.org").unwrap();
    let archive = mb.add_account(Account { email: "d@example.org".into(), kind: AccountKind::Microsoft, archive_of: Some(d), ..Default::default() });
    (mb, [a, b, c, d, shared, archive])
}

fn default(mb: &Mailbox) -> Option<Id> {
    mb.default_account().map(|a| a.id)
}

/// The first account until one is chosen; the chosen one after, in the rows too, whatever the
/// order of the folder pane; and nothing is written to the file until then.
#[test]
fn the_chosen_account_is_the_default_one() {
    let (mut mb, [a, b, _, d, ..]) = accounts();
    assert_eq!(default(&mb), Some(a));
    assert!(!serde_json::to_string(&mb).unwrap().contains("defaultAccountId"));
    assert_eq!(mb.set_default_account(b), Ok(true));
    assert_eq!(default(&mb), Some(b));
    assert_eq!(mb.account_rows().iter().filter(|row| row.is_default()).map(|row| row.id).collect::<Vec<_>>(), [b]);
    assert_eq!(mb.set_default_account(b), Ok(false), "already the default");
    mb.move_account(d, Some(a)).unwrap();
    assert_eq!(default(&mb), Some(b));
}

/// A shared mailbox, an online archive and an account that can't send are refused, and so is an
/// account that isn't there; the default stays as it was.
#[test]
fn an_account_that_cant_be_the_default_is_refused() {
    let (mut mb, [a, _, c, d, shared, archive]) = accounts();
    for id in [a, c, shared, archive, 999] {
        assert!(mb.set_default_account(id).is_err(), "{id}");
        assert_eq!(default(&mb), Some(a));
    }
    assert_eq!(mb.set_default_account(d), Ok(true));
}

/// Kept in the file; once its account is removed, or when a file names one that isn't there, the
/// default is the first account again.
#[test]
fn the_choice_is_kept_and_falls_back_when_its_account_goes() {
    let (mut mb, [a, b, ..]) = accounts();
    mb.set_default_account(b).unwrap();
    let json = serde_json::to_string(&mb).unwrap();
    assert!(json.contains(&format!("\"defaultAccountId\":{b}")), "{json}");
    let back: Mailbox = serde_json::from_str(&json).unwrap();
    assert_eq!(default(&back), Some(b));
    mb.remove_account(b).unwrap();
    assert_eq!((default(&mb), mb.default_account_id), (Some(a), 0));
    let (_, [.., shared, archive]) = accounts();
    for odd in ["12345", "\"b\"", "-1", "null", &shared.to_string(), &archive.to_string()] {
        let file = json.replace(&format!("\"defaultAccountId\":{b}"), &format!("\"defaultAccountId\":{odd}"));
        let read: Mailbox = serde_json::from_str(&file).unwrap();
        assert_eq!(default(&read), Some(a), "{odd}");
    }
}

/// A file naming an account that isn't there, by the id the next account added would get: put
/// right when the file is read, so that account doesn't become the default by itself.
#[test]
fn a_default_that_isnt_there_is_cleared_when_the_file_is_read() {
    let (mb, [a, b, ..]) = accounts();
    let next = mb.clone().add_account(Account { email: "e@example.org".into(), kind: AccountKind::Imap, outgoing: smtp(), ..Default::default() });
    let mut chosen = mb.clone();
    chosen.set_default_account(b).unwrap();
    let file = serde_json::to_string(&chosen).unwrap().replace(&format!("\"defaultAccountId\":{b}"), &format!("\"defaultAccountId\":{next}"));
    let mut read: Mailbox = serde_json::from_str(&file).unwrap();
    assert!(read.repair().iter().any(|line| line.contains("default account")));
    assert_eq!(read.default_account_id, 0);
    let added = read.add_account(Account { email: "e@example.org".into(), kind: AccountKind::Imap, outgoing: smtp(), ..Default::default() });
    assert_eq!((added, default(&read)), (next, Some(a)));
    // A choice that is one stays.
    let mut kept: Mailbox = serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
    assert!(!kept.repair().iter().any(|line| line.contains("default account")));
    assert_eq!(default(&kept), Some(b));
}
