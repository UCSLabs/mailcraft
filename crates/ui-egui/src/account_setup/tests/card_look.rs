// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Add an account in the card look, as the design has it: Cancel beside Connect, which closes it
//! before anything has started; the other themes keep its X alone.

use super::*;

#[test]
fn cancel_beside_connect_closes_add_an_account_in_the_card_look_only() {
    for (theme, cancel) in [("modernLight", true), ("modernDark", true), ("light", false), ("classicLight", false)] {
        let mut a = app(false);
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        a.execute("ui.dialog", json!({"name": "account", "email": "ada@example.org"})).unwrap();
        let mut h = window(a, (760.0, 560.0));
        assert_eq!(page(&h), Some(Page::Address), "{theme}");
        assert_eq!(h.query_by_label("Cancel").is_some(), cancel, "{theme}: Cancel offered");
        if cancel {
            let (connect, button) = (h.get_by_label("Connect").rect(), h.get_by_label("Cancel").rect());
            assert!(button.max.x < connect.min.x, "{theme}: Cancel {button:?} before Connect {connect:?}");
            click(&mut h, "Cancel");
            assert!(h.state().dialog.is_none(), "{theme}: closed");
            assert!(h.state().session.mailbox.accounts.iter().all(|a| a.email != "ada@example.org"), "nothing added");
        }
    }
}
