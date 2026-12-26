// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The dialog that lists an Exchange server account's public folders (#1263).

use mailcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::Services;

/// Two accounts with one address on two servers are told apart in the choice of accounts; one whose
/// address no other has is named by that alone.
#[test]
fn accounts_with_the_same_address_are_told_apart() {
    let mut a = MailApp::new(Session::empty(), Services::default());
    let mut add = |email: &str, host: &str| {
        let url = format!("https://{host}/EWS/Exchange.asmx");
        a.session.run("account.add", &json!({"email": email, "kind": "exchange", "ews": {"url": url}})).unwrap()["id"].as_u64().unwrap()
    };
    let (alone, first) = (add("noor@lumen.example", "mail.lumen.example"), add("ada@example.org", "exch01.example.org"));
    // (`account.add` takes an address once: a second one comes with a mailbox from a file.)
    let mut twin = a.session.mailbox.account(first).unwrap().clone();
    twin.id = first + 100;
    twin.ews.as_mut().unwrap().url = "https://exch02.example.org/EWS/Exchange.asmx".into();
    a.session.mailbox.accounts.push(twin);
    let said = |a: &MailApp, id: Id| mailcraft_engine::cmd::public_folders::named(&a.session.mailbox, a.session.mailbox.account(id).unwrap());
    assert_eq!(said(&a, alone), "noor@lumen.example");
    let (one, two) = (said(&a, first), said(&a, first + 100));
    assert!(one.starts_with("ada@example.org (") && one.contains("exch01.example.org"), "{one}");
    assert!(two.starts_with("ada@example.org (") && two.contains("exch02.example.org"), "{two}");
    // So are their public books of one name, on a contact's card (CodeRabbit on #3243).
    for (id, account) in [(9_001, alone), (9_002, first), (9_003, first + 100)] {
        a.session.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
            id,
            account,
            remote: "pf-phones".into(),
            name: "Phone list".into(),
            owner: mailcraft_model::contact_sync::FolderOwner::Public,
            ..Default::default()
        });
    }
    let book = |id: Id| crate::people_view::folder_name(&a.session.mailbox, id);
    assert_eq!(book(9_001), "Phone list (noor@lumen.example)");
    assert!(book(9_002).contains("exch01.example.org") && book(9_003).contains("exch02.example.org"), "{} {}", book(9_002), book(9_003));
    // The same server too: the number tells.
    a.session.mailbox.account_mut(first + 100).unwrap().ews.as_mut().unwrap().url = "https://exch01.example.org/EWS/Exchange.asmx".into();
    assert_ne!(said(&a, first), said(&a, first + 100));
    // So it does where the labels differ by a space at the end alone.
    a.session.mailbox.account_mut(first).unwrap().name = "Work".into();
    a.session.mailbox.account_mut(first + 100).unwrap().name = "Work ".into();
    assert_ne!(said(&a, first), said(&a, first + 100));
    // A long label, address or server doesn't push out what tells them apart, wherever that is.
    let long = "x".repeat(300);
    for (names, hosts) in [
        ([&long, &long], ["exch01", "exch02"]),
        ([&format!("{long}1"), &format!("{long}2")], ["exch01", "exch01"]),
        ([&long, &long], ["exch01", "exch01"]),
    ] {
        for (id, (name, host)) in [first, first + 100].into_iter().zip(names.into_iter().zip(hosts)) {
            let account = a.session.mailbox.account_mut(id).unwrap();
            (account.name, account.email) = (name.clone(), format!("ada.{long}@example.org"));
            account.ews.as_mut().unwrap().url = format!("https://{long}.{host}.example.org/EWS/Exchange.asmx");
        }
        let book = |id: Id| crate::people_view::folder_name(&a.session.mailbox, id);
        assert_ne!(book(9_002), book(9_003), "{hosts:?}");
        assert!(said(&a, first).chars().count() <= 200, "{}", said(&a, first));
    }
}
