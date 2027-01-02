// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A `ui.*` switch is turned over only when no `value` is given: a `null` is refused (#3071).
//! (`ui.backstage` and `ui.privateTitles` still take one for no `value`.)

use mailcraft_engine::Session;
use mailcraft_model::Mailbox;
use serde_json::json;

use crate::{MailApp, Services};

#[test]
fn a_switch_refuses_a_null_value_and_stays_as_it_was() {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), 0, 0), Services::default());
    for id in ["ui.repliesInWindow", "ui.showBcc", "ui.showCc", "ui.attachmentPictures", "ui.lightCompose", "ui.showFormattingMarks"] {
        let turned = app.execute(id, json!({})).unwrap();
        assert!(app.execute(id, json!({"value": null})).is_err(), "{id}");
        let back = app.execute(id, json!({})).unwrap();
        assert_ne!(turned, back, "{id} stayed as it was: one turn each way");
    }
}

/// Light messages, the collapsed ribbon and Remember Sign-in refuse a value that is neither true
/// nor false, as the other switches do: they were turned over by it, and Remember Sign-in turned
/// off that way forgot the sign-ins that were remembered.
#[test]
fn a_switch_is_not_turned_over_by_a_value_that_is_not_true_or_false() {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), 0, 0), Services::default());
    app.ui.remember_sign_in = true;
    app.ui.remembered_keys = vec!["a remembered sign-in".into()];
    let state = |app: &MailApp| (app.ui.light_messages, app.ui.ribbon_collapsed, app.ui.remember_sign_in, app.ui.remembered_keys.clone());
    let before = state(&app);
    for id in ["ui.lightMessages", "ui.collapseRibbon", "ui.rememberSignIn"] {
        for nonsense in [json!(null), json!("false"), json!("on"), json!(0), json!(1), json!([true]), json!({})] {
            assert!(app.execute(id, json!({"value": nonsense})).is_err(), "{id} {nonsense}");
            assert_eq!(state(&app), before, "{id} {nonsense}");
        }
    }
}
