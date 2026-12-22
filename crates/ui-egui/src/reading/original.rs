// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why the bytes a Digitally signed or Encrypted message came as aren't here (#30), in plain
//! words, for the bar of its Digital signature ([`super::signature`]) and the one of its
//! encryption ([`super::encrypted`]). Check Again is offered for the first of them alone: it can't
//! help with any other.

use mailcraft_engine::cmd::mail::check_again::OriginalMissing;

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
    }
}
