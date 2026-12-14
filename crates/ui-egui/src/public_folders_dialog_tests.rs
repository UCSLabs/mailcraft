// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The public folders dialog reads the account it is given as a number, strictly: an account
//! named any other way names none, and the dialog must not open on another account than the
//! command names (#1365 review).

use mailcraft_engine::Session;
use serde_json::json;

use crate::dialogs::Dialog;
use crate::{MailApp, Services};

fn app_with_exchange_account() -> (MailApp, u64) {
    let mut session = Session::empty();
    let added = session
        .run(
            "account.add",
            &json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap();
    let account = added["id"].as_u64().unwrap();
    (MailApp::new(session, Services::default()), account)
}

#[test]
fn the_public_folders_dialog_reads_its_account_strictly() {
    let (app, account) = app_with_exchange_account();
    let named = Dialog::open("publicFolders", &app, &json!({"account": account}));
    assert!(matches!(&named, Some(Dialog::PublicFolders { account: a, .. }) if *a == account), "the dialog opens under the account named");
    let bare = Dialog::open("publicFolders", &app, &json!({}));
    assert!(matches!(&bare, Some(Dialog::PublicFolders { account: a, .. }) if *a == account), "with none named it takes the first eligible account");
    assert!(
        Dialog::open("publicFolders", &app, &json!({"account": account.to_string()})).is_none(),
        "an account named as text is no account, and the dialog stays shut rather than opening on some other one"
    );
}
