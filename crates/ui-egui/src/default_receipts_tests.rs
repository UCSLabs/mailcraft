// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2127: the two receipts every message can ask for are chosen in File › Options › Mail.

use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::people_view::testing;

#[test]
fn each_receipt_has_its_own_box_in_the_options() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    w.run_steps(3);
    let chosen = |w: &testing::Window| {
        let p = &w.state().session.prefs;
        (p.request_delivery_receipt, p.request_read_receipt)
    };
    for (label, wanted) in [("Always request a delivery receipt", (true, false)), ("Always request a read receipt", (true, true))] {
        w.get_by_label(label).scroll_to_me();
        w.run_steps(30);
        w.get_by_label(label).click();
        w.run_steps(3);
        assert_eq!(chosen(&w), wanted, "{label}");
    }
    w.get_by_label("Always request a delivery receipt").click();
    w.run_steps(3);
    assert_eq!(chosen(&w), (false, true));
}
