// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folders' own sorts in `ui.json` (#2828) go back only to the mailbox they were picked in.

use mailcraft_engine::Session;
use serde_json::json;

use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

fn app(path: &str) -> MailApp {
    let mut session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    session.path = Some(path.into());
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a
}

#[test]
fn folder_sorts_come_back_only_to_their_own_mailbox() {
    let mut a = app("a.mailcraft");
    a.execute("file.options", json!({"defaultSort": {"by": "read"}})).unwrap();
    a.execute("view.sort", json!({"by": "size"})).unwrap();
    let saved = a.prefs();
    assert!(!saved.folder_sorts_mailbox.contains("a.mailcraft"), "no path in the plain settings");

    let mut same = app("a.mailcraft");
    same.apply_prefs(saved.clone());
    assert_eq!(same.session.folder_sorts().len(), 1);

    let mut other = app("b.mailcraft");
    other.apply_prefs(saved);
    assert!(other.session.folder_sorts().is_empty());
}
