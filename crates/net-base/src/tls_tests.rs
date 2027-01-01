// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The settings of a secure connection. What the system's check of a certificate lets through is
//! tested against the fake IMAP server, in `mailcraft-net` (`verifier_tests`).

#[test]
fn the_settings_for_mail_and_pictures_build_from_the_system() {
    for purpose in [crate::tls::Purpose::Mail, crate::tls::Purpose::Picture] {
        let config = crate::tls::client_config(purpose).unwrap();
        assert_eq!(config.alpn_protocols.is_empty(), purpose == crate::tls::Purpose::Mail);
    }
}
