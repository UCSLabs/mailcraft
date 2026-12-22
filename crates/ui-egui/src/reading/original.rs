// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why the bytes a Digitally signed or Encrypted message came as aren't here (#30), in plain
//! words, for the bar of its Digital signature ([`super::signature`]) and the one of its
//! encryption ([`super::encrypted`]). Check Again is offered for the first of them alone: it can't
//! help with any other. Once the owner's storage limit is reached, the way to it is offered.

use mailcraft_engine::cmd::mail::check_again::OriginalMissing;
use serde_json::json;

use crate::MailApp;

pub(super) fn said(missing: OriginalMissing) -> &'static str {
    match missing {
        OriginalMissing::CheckAgain => tl!("MailCraft doesn't have the bytes this message came as. Check Again downloads them."),
        OriginalMissing::Coming => tl!("The bytes this message came as are downloaded at the next Send/Receive."),
        OriginalMissing::NotThere => {
            tl!("This message didn't come complete as it was signed or encrypted, so downloading it again wouldn't help.")
        }
        OriginalMissing::NoServer => {
            tl!("MailCraft doesn't have the bytes this message came as, and no server has the message to download them from.")
        }
        OriginalMissing::NotWhole => tl!("This message isn't downloaded whole yet."),
        OriginalMissing::Moving => {
            tl!("This message is being moved to another account. The bytes it came as can be downloaded once it's there.")
        }
        OriginalMissing::PartRemoved => {
            tl!("A part of this message was removed here, so it's no longer the message that was signed or encrypted.")
        }
        OriginalMissing::NoRoom => {
            tl!("There's no room in memory for the bytes this message came as. Removing other signed or encrypted messages makes some.")
        }
        OriginalMissing::StorageLimit => {
            tl!("Your storage limit for signed and encrypted messages is reached, so the bytes this message came as weren't kept.")
        }
    }
}

/// The button on either bar that leads to the owner's storage limit, when that is what `missing`
/// says; whether it was clicked. It only shows the setting.
pub(super) fn limit_button(ui: &mut egui::Ui, missing: OriginalMissing) -> bool {
    missing == OriginalMissing::StorageLimit
        && ui
            .add(egui::Button::new(egui::RichText::new(tl!("Storage Limit")).font(crate::theme::regular(11.0))).small())
            .on_hover_text(tl!("Show the storage limit in File › Options"))
            .clicked()
}

/// File › Options at the row of the storage limit.
pub(super) fn show_limit(app: &mut MailApp, ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(crate::backstage::show_originals_limit(), true));
    let _ = app.run("ui.backstage", json!({"value": true, "page": "options"}));
}
