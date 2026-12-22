// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the window says of a Digitally signed or Encrypted message without the bytes it came as
//! (#30): why they aren't here, Check Again where it downloads them and nowhere else, and never
//! that the words shown are what was signed. The messages are invented.

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_model::sync::ServerMessage;
use mailcraft_model::{AccountKind, Mailbox, Message};
use serde_json::json;

use crate::{MailApp, Services};

pub(super) type Window = egui_kittest::Harness<'static, MailApp>;

const CHECK_AGAIN: &str = "MailCraft doesn't have the bytes this message came as. Check Again downloads them.";
const COMING: &str = "The bytes this message came as are downloaded at the next Send/Receive.";
const NOT_THERE: &str = "This message didn't come complete as it was signed or encrypted, so downloading it again wouldn't help.";
const NO_SERVER: &str = "MailCraft doesn't have the bytes this message came as, and no server has the message to download them from.";
const PART_REMOVED: &str = "A part of this message was removed here, so it's no longer the message that was signed or encrypted.";
const NO_ROOM: &str = "There's no room in memory for the bytes this message came as. Removing other signed or encrypted messages makes some.";
const REASONS: [&str; 6] = [CHECK_AGAIN, COMING, NOT_THERE, NO_SERVER, PART_REMOVED, NO_ROOM];

/// A signed message whose text is HTML.
pub(super) const SIGNED: &[u8] = b"From: Ada <ada@example.org>\r\nTo: avery@example.org\r\nSubject: Signed\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"b\"\r\n\r\n\
--b\r\nContent-Type: text/html\r\n\r\n<p>The survey is done.</p>\r\n--b\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
Content-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\nZHVtbXk=\r\n--b--\r\n";
pub(super) const ENCRYPTED: &[u8] = b"From: Ada <ada@example.org>\r\nTo: avery@example.org\r\nSubject: Vault\r\nMIME-Version: 1.0\r\n\
Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\r\nContent-Transfer-Encoding: base64\r\n\r\nMA8GCSqGSIb3DQEHA6ACMAA=\r\n";

/// The window with `bytes` open, read without the bytes it came as from an account of `kind`,
/// `change`d first.
pub(super) fn window(kind: AccountKind, bytes: &[u8], change: impl FnOnce(&mut Message)) -> (Window, u64) {
    let mut mb = Mailbox::with_local_account("Avery", "avery@example.org");
    mb.accounts[0].kind = kind;
    let inbox = mb.inbox().unwrap();
    let mut m = mailcraft_mime_model::parse(bytes);
    m.folder = inbox;
    if kind != AccountKind::Local {
        m.server = Some(ServerMessage { id: "AAkA1".into(), folder: "F".into(), ..Default::default() });
    }
    change(&mut m);
    let id = mb.add_message(m).unwrap();
    let mut s = Session::at(mb, 1_794_182_400, 0);
    s.run("folder.select", &json!({"id": inbox})).unwrap();
    let mut app = MailApp::new(s, Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut harness =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    harness.state_mut().execute("mail.select", json!({"id": id})).unwrap();
    harness.run_steps(4);
    (harness, id)
}

pub(super) fn says(harness: &Window, text: &str) -> bool {
    harness.query_all_by_label_contains(text).next().is_some()
}

/// The one reason `harness` gives, and whether it offers Check Again.
fn said(harness: &Window) -> (Vec<&'static str>, bool) {
    let reasons = REASONS.into_iter().filter(|r| says(harness, r)).collect();
    (reasons, harness.query_all_by_label("Check Again").next().is_some())
}

#[test]
fn a_signed_message_in_html_without_its_bytes_has_its_bar_and_never_says_its_words_were_signed() {
    let (mut harness, id) = window(AccountKind::Exchange, SIGNED, |_| {});
    assert!(harness.state().hit.rect("digitalSignature", id).is_some());
    assert!(says(&harness, "This message came with a Digital signature that can't be checked, so what's shown here may not be what was signed."));
    assert!(!says(&harness, "Digitally signed by"));
    assert_eq!(said(&harness), (vec![CHECK_AGAIN], true));
    // Asked for: said, and no longer offered.
    harness.get_by_label("Check Again").click();
    harness.run_steps(4);
    assert!(harness.state().session.mailbox.message(id).unwrap().original_wanted);
    assert_eq!(said(&harness), (vec![COMING], false));
}

#[test]
fn both_bars_give_the_true_reason_and_offer_check_again_only_where_it_helps() {
    type Change = fn(&mut Message);
    let cases: [(&str, AccountKind, Change, &str, bool); 5] = [
        ("a server has it", AccountKind::Exchange, |_| {}, CHECK_AGAIN, true),
        ("no server has it", AccountKind::Local, |_| {}, NO_SERVER, false),
        ("gone from its server", AccountKind::Exchange, |m| m.server.as_mut().unwrap().gone = true, NO_SERVER, false),
        ("a part removed", AccountKind::Exchange, |m| m.parts_removed = true, PART_REMOVED, false),
        ("no room for it", AccountKind::Exchange, |m| m.original_no_room = mailcraft_model::MAX_ORIGINALS_IN_MEMORY + 1, NO_ROOM, false),
    ];
    for (what, kind, change, reason, offered) in cases {
        for bytes in [SIGNED, ENCRYPTED] {
            let (harness, _) = window(kind, bytes, change);
            assert_eq!(said(&harness), (vec![reason], offered), "{what}: {}", String::from_utf8_lossy(bytes));
        }
    }
    // Downloaded, and its server's copy isn't a whole Encrypted message: not offered again.
    let (harness, _) = window(AccountKind::Exchange, ENCRYPTED, |m| m.original_asked = true);
    assert_eq!(said(&harness), (vec![NOT_THERE], false));
}

/// What the bar says of a message it can't vouch for is long, and is read to its end: it goes on
/// to a next line rather than under the buttons.
#[test]
fn the_bar_of_a_signature_that_cant_be_checked_is_never_under_its_buttons() {
    let (harness, _) = window(AccountKind::Exchange, SIGNED, |_| {});
    let said = harness.get_by_label_contains("may not be what was signed").rect();
    for button in ["Check Again", "Details"] {
        let button = harness.get_by_label(button).rect();
        assert!(said.right() <= button.left(), "{said:?} and {button:?}");
    }
}
