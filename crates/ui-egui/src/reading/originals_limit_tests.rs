// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's storage limit for signed and encrypted messages in the window: its row in File ›
//! Options with what is used beside it, and the way to it from a message that came once it was
//! reached, on either bar.

use egui_kittest::kittest::Queryable as _;
use mailcraft_model::AccountKind;
use serde_json::json;

use super::original_tests::{ENCRYPTED, SIGNED, says, window};

const REACHED: &str = "Your storage limit for signed and encrypted messages is reached, so the bytes this message came as weren't kept.";

#[test]
fn a_message_past_the_limit_leads_to_the_setting_and_offers_no_download_until_it_is_raised() {
    for (bytes, bar) in [(SIGNED, "digitalSignature"), (ENCRYPTED, "encryption")] {
        // (It needs 2 MB, and the limit is 1.)
        let (mut harness, id) = window(AccountKind::Exchange, bytes, |m| m.original_no_room = 2 << 20);
        harness.state_mut().session.path = Some("mailbox.mailcraft".into());
        harness.state_mut().execute("file.options", json!({"originalsLimit": 1})).unwrap();
        harness.run_steps(4);
        assert!(harness.state().hit.rect(bar, id).is_some());
        assert!(says(&harness, REACHED), "{bar}");
        assert!(harness.query_by_label("Check Again").is_none(), "{bar}");
        harness.get_by_label("Storage Limit").click();
        harness.run_steps(6);
        assert!(harness.state().ui.backstage && harness.state().ui.backstage_page == "options");
        let row = harness.state().hit.rect("optionOriginalsLimit", 0).expect("the row");
        assert!(row.top() > 0.0 && row.bottom() < 900.0, "in view: {row:?}");
        // Raised there, and back at the message.
        harness.state_mut().execute("file.options", json!({"originalsLimit": 5 * 1024})).unwrap();
        harness.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
        harness.run_steps(4);
        assert!(!says(&harness, REACHED) && harness.query_by_label("Check Again").is_some(), "{bar}");
    }
}

#[test]
fn file_options_shows_the_limit_and_what_is_used() {
    let (mut harness, id) = window(AccountKind::Exchange, SIGNED, |_| {});
    let kept = mailcraft_model::ContentRef { sha256: [7; 32], len: 3 << 29 };
    harness.state_mut().session.mailbox.message_mut(id).unwrap().original =
        Some(mailcraft_model::Original { data: std::sync::Arc::default(), kept: Some(kept) });
    harness.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    harness.run_steps(4);
    assert!(says(&harness, "1.5 GB used"));
    let shown = |harness: &super::original_tests::Window| {
        let row = harness.state().hit.rect("optionOriginalsLimit", 0).unwrap();
        harness.query_all_by_role(egui::accesskit::Role::ComboBox).find(|c| c.rect().intersects(row)).and_then(|c| c.value()).unwrap_or_default()
    };
    assert_eq!(shown(&harness), "No limit");
    for (mb, said) in [(5 * 1024, "5 GB"), (1536, "1.5 GB"), (0, "No limit")] {
        harness.state_mut().execute("file.options", json!({"originalsLimit": mb})).unwrap();
        harness.run_steps(2);
        assert_eq!(shown(&harness), said);
    }
}
