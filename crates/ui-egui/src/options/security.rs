// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Security: the owner's certificates and keys, and other people's Public keys
//! (`crate::security` draws both and does what is asked of them).

use super::{BASE, Kind, Section, Setting};
use crate::security;

const PAGE: Setting = Setting { page: Section::Security, ..BASE };

pub(super) static SETTINGS: &[Setting] = &[
    Setting {
        group: tl_later!("Your certificates and keys"),
        label: tl_later!("Certificates and keys"),
        words: tl_later!("digital signatures and encryption, S/MIME, PGP, OpenPGP, GnuPG, sign, encrypt, decrypt, smartcard, import"),
        tip_now: Some(security::gnupg_read),
        note: Some(security::own_keys_said),
        on_heading: true,
        kind: Kind::Own(security::own_keys_controls),
        below: Some(security::own_keys_list),
        ..PAGE
    },
    Setting {
        group: tl_later!("Public keys of other people"),
        label: tl_later!("Public keys"),
        words: tl_later!("S/MIME, PGP, OpenPGP, signature, verify, fingerprint, import"),
        tip: tl_later!("For checking Digital signatures. Collected from signed mail, or imported."),
        on_heading: true,
        kind: Kind::Own(security::public_keys_controls),
        below: Some(security::public_keys_list),
        ..PAGE
    },
];
