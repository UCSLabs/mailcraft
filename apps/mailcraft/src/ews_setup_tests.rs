// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mapping of a setup transport's failures: an answer refused for its weight says its own
//! name instead of joining the failures of no known kind — the truth the runner's transport has
//! said since #1947, said at account setup too (#1783).

use super::*;

#[test]
fn an_answer_refused_for_its_weight_says_so_when_adding_an_account() {
    let said = |why: &str| NetError::Proto(mailcraft_proto::ProtoError::Protocol(why.into()));
    assert_eq!(transport_failure(said("the server's answer is longer than 64 KB")), TransportError::BodyTooLarge);
    assert_eq!(transport_failure(said("the server's answer is garbled")), TransportError::Other);
}

#[test]
fn a_search_host_that_offers_only_older_encryption_is_a_secure_connection_that_failed() {
    // What the search hears of such a server, as it asks for no older encryption (`older_kinds_tests`
    // holds it to that), and what it would hear if it did: the same. As no server at all, the lowest
    // reason, it would lose to any other host's answer (#1881).
    let host = || "autodiscover.example.org".to_owned();
    assert_eq!(transport_failure(NetError::Tls { host: host(), reason: "no suite in common".into() }), TransportError::Tls);
    assert_eq!(transport_failure(NetError::OlderEncryption { host: host() }), TransportError::Tls);
}
